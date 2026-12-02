# GFX10 instruction census over the saved title container corpus

Status: closes the gap recorded in `docs/research/shortcut-sites-audit.md` section 6 ("No
instruction-level census of the 2,010 containers was made"). Executed read-only on the owner's fork
`feat/pc-native-memory` at HEAD **5297819** (working tree clean), 2026-12-02. The only write in the
repository is this file. The parser/decoder and the full per-opcode CSV live outside the repository
under `C:\work\gdkx-tools\instr-census\`; the saved corpus `C:\work\victory-test\shaders-r2`
was read, not modified (no title run, no build, no cargo). Evidence labels: **EXPERIMENTALLY-VERIFIED**
(a saved artefact re-read or parsed this round), **SOURCE-CONFIRMED** (repository file:symbol),
**DOCUMENT-SUPPORTED** (a repository record), **INFERRED** (reachability reasoning only),
**UNKNOWN**. NDA/GPL-3.0 boundary: this record carries only independently derived counts and tables,
repository symbols and line numbers; no container bytes, no native ISA text, no `-dumpbin` output,
no header or NDA document text is reproduced. The opcode names are the repository's own decoder table
(`crates/victory-shader/src/gfx10/opcodes.rs`, generated from Mesa's MIT-licensed GFX10 table and
already shipped in the repository).

## 0. Result

- **3,710,418 instructions decoded from the 2,010 native programs** of the saved corpus, per stage
  CS 653 / MS 380 / PS 785 / VS 192 programs (the recorded population), 372 distinct opcodes
  (VS 196, PS 280, CS 345, MS 197) - **0 decode errors, 0 unknown opcodes, 0 unknown encodings**.
  EXPERIMENTALLY-VERIFIED by the out-of-tree parse this round.
- **The decoder's names cover every opcode the title uses**: all 372 decode to a name in
  `gfx10/opcodes.rs`, so the "unknown opcode" refusal at `ir.rs:191-194` is never reached, and no
  encoding falls out of `mod.rs:212-307`. 98.26% of the native code bytes (20,343,720 of
  20,704,000) are inside decoded instructions; the rest lies after the program end where the
  compiler's constant table is kept (the layout is SOURCE-CONFIRMED `native.rs:61`,
  `lower.rs:1664-1668`; attributing every residual byte to it is INFERRED).
- **Support classification of the 372 used opcodes** (static, from the repository source, §2):
  286 **decoded+translated** (2,556,553 instructions, 68.9%), 61 **approximated** (738,500, 19.9%),
  18 **structural** control/lane-mask ops (160,060, 4.3%), 5 **dropped** as no-effect (253,512,
  6.8%), 2 **refused at instruction level** (1,793, 0.05%).
- **Only two opcodes are refused by name**: `s_setreg_imm32_b32` (1,752 sites; hardware MODE and
  flat-scratch registers are not modelled, `lower.rs:6623-6630`) and `s_swappc_b64` (41; the vertex-fetch call,
  whose results arrive as inputs). Neither failed a program: the recorded run has 2,010 "shader
  translated" and 0 "does not translate" lines, and every corpus file matches one of those lines
  (§1.4, §5).
- **The approximated class is 61 opcodes / 738,500 instructions (19.9%)**, broken down and
  ranked in §4.5: fused f32 multiply-adds 590,248 (`lower.rs:9227`), the reciprocal family 51,972
  (`lower.rs:9429`), typed/CBV buffer access 37,279 (`lower.rs:7723,12885,13122`), first-lane
  reads 17,392 (`lower.rs:9908`), interpolation 17,293 (`lower.rs:2833`), f16 arithmetic and
  result rounding 9,701 (`lower.rs:10434,10477,10788`), image access 8,856
  (`lower.rs:11993,12339,12401,12570`), exports 6,179 (`lower.rs:13403`), and sin/cos 4,456
  (`lower.rs:4211`).
- **The single largest approximation is not an opcode**: 1,735,987 instructions (46.8%) run inside
  wave64 programs, whose lowering uses the half-wave "local waves" form when the exact form and the
  folded form are not available (`emit/mod.rs:788-830`, `lower.rs:714`). The census quantifies
  what the shortcut audit had only as an INFERRED class.
- **The dropped class is real and large**: `s_waitcnt` (188,343), `s_nop` (47,896),
  `v_nop` (15,239), `s_inst_prefetch` (2,010 = one per container), `s_waitcnt_vscnt` (24).
  The layer treats the waits as scheduling-only (`ir.rs:1-5,1479-1499`) and models ordering with
  its own fences/barriers; that substitution is the one place this census cannot verify from
  container data alone (INFERRED, §4.5 R3).
- **Cross-checks agree** (§5): the out-of-tree parser reproduces `shaders-r2-census.txt` exactly
  (2,010 containers, per-stage population, FSSM 0x101, one program each) and the wave32 counts of
  `docs/research/title-shader-census.md` section 3 exactly; all 2,010 corpus files link to the
  saved translation log (1,970 exact hash+stage matches plus the 40 pixel sample-mask twins whose
  base hash the log repeats).
- **What the census does not prove**: that each instruction's *emitted DXIL* is bit-exact - the saved
  translated `.dxil` is LLVM bitcode and no bitcode parser was built here. The support column is a
  static classification from the translation source, not a run of the translator (§10).

## 1. Method

### 1.1 The corpus and the run it came from

The corpus is the record of `docs/research/title-shader-census.md` section 1: the title's own
shader containers written by `pipeline.rs:176-186` with `VICTORY_SHADER_SAVE` during the
round-66 same-stage run. `C:\work\victory-test\shaders-r2` holds 4,020 files: 2,010
`<hash>.<stage>.cdxil` (the container as the title handed it over) and 2,010
`<hash>.<stage>.dxil` (the layer's translated output). Forty of the pixel containers are the
sample-mask twins the layer makes for draws under the console's sample mask (`pipeline.rs:72`,
`pipeline.rs:181`); their stem carries `-mask`.

The saved run log read for the cross-check is `C:\work\victory-test\run-shadersave-r2.err.log`.
It holds exactly 2,010 "shader translated stage=... hash=..." lines and 0 "does not translate"
lines, and its stage counts are vertex 192, pixel 785, compute 653, mesh 380 - the corpus
population. This round's per-file check (out-of-tree `crosscheck3.py`):
2,010 of 2,010 corpus files match a log line; 1,970 match (stage, hash) exactly, and the 40
`-mask` twins match the base hash of their non-mask sibling, which the log carries as a duplicate
line (40 duplicated (stage, hash) lines in total). EXPERIMENTALLY-VERIFIED.

### 1.2 Program extraction (port of `native.rs`)

The out-of-tree parser follows `native.rs` exactly, on the container's `DXIL` part
(`dxbc.rs:69-120` container shape: `DXBC`, part offset table at 0x20, parts
`fourcc,size,data`):

- `native_programs` (`native.rs:442-470`): the `XDAT` index at part+0x18, u32 entry count,
  u32 "0x24 seen", then 12-byte entries `kind, offset, size` (part-relative). Only kinds
  `0x0c` (raw FSSM) and `0x0d` (XBCH-wrapped FSSM) carry programs.
- `XBCH` (`native.rs:696-714`): version 3, u64 packed size, u64 unpacked size, zlib stream at
  +0x18; inflated exactly to the declared size.
- FSSM (`native.rs:768-865`): magic `FSSM`, u32 version 0x101, u64 payload size, then the payload:
  u64 graphics slot count (6) and offset slots LS 0x08 / HS 0x10 / ES 0x18 / GS 0x20 / VS 0x28 /
  PS 0x30 / MS 0x48 / CS 0x60, absent = `0xDEADBEEFDEADBEEF`. Each present record is 0x54 bytes;
  the code blob is payload[u64 at +0x00 .. +u64 at +0x08], and **wave32 is record+0x14 bit 5**
  (`native.rs:98-99` and `native.rs:856`; the flag is settled on this corpus in
  `title-shader-census.md` section 3).
- The corpus has exactly one program per container and it is always one of CS/MS/PS/VS -
  reproduced here as identical stage counts to `shaders-r2-census.txt` (§1.4).

### 1.3 Instruction decoding (port of `gfx10/mod.rs`)

The decoder is an independent Python port of the repository's decoder, with the opcode name table
parsed from `gfx10/opcodes.rs` at run time (19 tables, 1,233 names), so names cannot drift from
the repository source:

- `decode` (`mod.rs:82-115`): instructions are found by following control flow from offset 0
  (never a linear sweep), so the compiler's constant table after `s_endpgm` is not decoded;
  branches are followed, and a branch landing inside another instruction is an error.
- `instruction` (`mod.rs:212-307`): the encoding/opcode/length split - VOP2/VOP1/VOPC by the top
  bits, SOP2/SOPK/SOP1/SOPC/SOPP by 0b10, VINTRP/VOP3P/VOP3/DS/FLAT-GLOBAL-SCRATCH/MUBUF/MTBUF/MIMG/
  SMEM/EXP by the 110xxx space - with the length rules: literal dwords when src0 is
  0xFF/0xF9/0xFA/0xE9/0xEA (VOP2/VOP1/VOPC) or a src is 0xFF (SOP2/SOPC/SOP1), the madmk family's
  inline constant, `s_setreg_imm32_b32`'s extra dword, the VOP3/VOP3P literal rule, MIMG's
  non-sequential address dwords (bits 2:1) and EXP's fixed two words.
- `flow` / `far_jump` (`mod.rs:117-210`): `s_endpgm`/`s_endpgm_saved`/
  `s_endpgm_ordered_ps_done`/`s_code_end` stop; `s_branch` jumps; `s_cbranch_*` and
  `s_call_b64` branch; `s_setpc_b64` stops and is resolved to a target when it is the compiler's
  `s_getpc_b64` + `s_add_u32`/`s_sub_u32` + carry far-jump form (the code looks back over the
  straight-line run).
- `name` (`mod.rs:341-375`): the table lookup, including VOP3's aliasing of the VOPC (0x000-0x0FF),
  VOP2 (+0x100) and VOP1 (+0x180) encodings.
- The PS export-word patch (`native.rs:186-210`, `patched_code`) is deliberately not applied: it
  replaces operand words of export instructions for the pipeline's format, which changes no opcode,
  encoding or instruction length, so it cannot change the census.
- The decoder's error class (`ShaderError::Isa`) is counted: 0 occurrences.

### 1.4 Validation of the method (what makes the numbers trustworthy)

1. Reproducing the recorded container census (EXPERIMENTALLY-VERIFIED): 2,010 containers, 0 errors,
   one native program per container, FSSM version 0x101 for all, stage records
   CS 653 / MS 380 / PS 785 / VS 192 - identical to `C:\work\victory-test\shaders-r2-census.txt`
   (the artifact `title-shader-census.md` section 2 records).
2. Wave-width split: decoded record bit 5 gives CS 234/653 and PS 244/785 wave32, VS 0/192 and
   MS 0/380 - identical to `title-shader-census.md` section 3's table.
3. Saved-run linkage: 2,010/2,010 corpus files link to the 2,010 "shader translated" log lines and
   the log has no refusal line (§1.1).
4. Decode health: 0 errors, 0 unknown opcodes, 0 unknown encodings, 98.26% of the code bytes covered
   by decoded instructions. A wrong instruction length almost certainly shows up as an unknown
   opcode, an unknown encoding or a branch landing inside an instruction on some program; none of the
   2,010 produced any. (INFERRED argument, SOURCE-CONFIRMED error paths `mod.rs:112,295,377`.)
5. The remaining 360,280 code bytes are not instructions: they lie after the program end, where the
   compiler keeps its constant table, per the repository's own code-layout notes (`native.rs:61`;
   `lower.rs:1162-1195` `code_table_start`/`code_table_after`). The layout is
   SOURCE-CONFIRMED; attributing every residual byte to it is INFERRED. The coverage figure is
   therefore a health metric, not a completeness gap for the census.

**What was not cross-checked**: individual opcode-to-DXIL semantics. The saved translated `.dxil`
containers hold LLVM bitcode (its name table is not plain text in these files), and no DXIL bitcode
parser was built for this task. The support status below is therefore static (from the translation
source), not an execution result; only the population/cross-checks in this section are
EXPERIMENTALLY-VERIFIED.

### 1.5 Support classification

Each of the 372 used opcodes is classified once, by name, from the repository's translation source:

- the handler that consumes its encoding family (§2) and whether that handler names the opcode,
  a prefix family, or a generic field pattern;
- explicit name-refusals and the DROPPED list;
- the documented `shortcut:` markers (the 35 in `emit/lower.rs` recorded by
  `docs/research/shortcut-sites-audit.md`), matched to the opcodes they are reachable from.

A site is recorded with its `file:line`; the classification is SOURCE-CONFIRMED for the code path
and INFERRED where reachability depends on runtime data the container does not carry (a descriptor
being a CBV, a sampler being anisotropic, a primitive being a line). The machine-readable table is
`C:\work\gdkx-tools\instr-census\out\opcodes.csv` (opcode, per-stage counts, wave32/wave64
counts, programs containing it, encodings, status, evidence). Scripts:
`gfx10_census.py` (extraction and decode), `census2.py` (wave split, container hashes),
`classify_final.py` (status table), `crosscheck*.py` (log linkage), `stats.py`, `tables.py`.

## 2. How the layer consumes an opcode (the support model)

| step | mechanism | evidence |
|---|---|---|
| decode and name | encoding/opcode/length split; the name table resolves the opcode or gives None | `gfx10/mod.rs:212-375`, `gfx10/opcodes.rs` |
| IR build | every instruction becomes one `Inst`; **no name means "unknown opcode" and refuses the program**; the DROPPED list becomes no instruction; a few names are refused here outright (relative scalar moves, `s_call_b64`/`s_rfe_b64`; most SOPP names outside the allow-list; the SMEM name class; a buffer data operand that is neither load/store/atomic) | `ir.rs:137-230`, `191-194`, `1479-1499`, `1551-1555`, `1584-1599`, `1601-1624`, `1710-1744` |
| structurisation | branch shapes and lane-mask operations (EXEC/VCC save/restore, `s_wqm`, compares into masks) become per-lane booleans and branches; no DXIL arithmetic is emitted for them | `structure.rs:1-20`, `1150`, `1437` |
| lowering | one handler per encoding family; each handler returns the DXIL ops or an error reason | `lower.rs:6347-6498`, `6419-6484`, `1166-1174` |
| error semantics | an error on an instruction with a memory/export side effect, or on `s_barrier`, **refuses the program**; otherwise the written values are `Missing` and the program is refused only where something with an effect needs them | `lower.rs:1166-1174`, `6488-6497` |
| wave64 | wave64 program on a 32-lane host: exact form, else folded form (`crate::fold`, host wave = console wave), else "local waves" (each 32-lane half as a wave: APPROXIMATE), else refused | `emit/mod.rs:788-830`, `fold.rs:1435`, `lower.rs:714` |

Status codes used in this record:

| code | meaning |
|---|---|
| **T** | decoded and translated by a named handler path (no documented divergence marker) |
| **A** | decoded and translated, but a documented `shortcut:` marker records a known divergence reachable from this opcode |
| **S** | structural: control flow / lane-mask state consumed by structurisation, not arithmetic |
| **D** | dropped as having no effect on results (`ir.rs:1479-1499`) |
| **R** | refused at instruction level by name: the handler returns `Err` and the program survives only where the value is never needed |

Consequence, and why an "R" opcode can exist in a corpus where 2,010 of 2,010 programs translated:
the two R names are not memory or export side effects, so their errors become `Missing` values
that nothing in these programs needed (for `s_swappc_b64` the fetched results arrive as inputs; for
`s_setreg_imm32_b32` the register is the hardware's float MODE, which no host value can present).

## 3. The census

### 3.1 Population

| stage | programs | wave32 | wave64 | instructions | distinct opcodes | T | A | D | S | R |
|---|---|---|---|---|---|---|---|---|---|---|
| VS | 192 | 0 | 192 | 32,132 | 196 | 21,414 (66.6%) | 7,144 (22.2%) | 2,561 (8.0%) | 960 (3.0%) | 53 (0.2%) |
| PS | 785 | 244 | 541 | 1,997,278 | 280 | 1,372,874 (68.7%) | 424,310 (21.2%) | 128,965 (6.5%) | 70,202 (3.5%) | 927 (0.0%) |
| CS | 653 | 234 | 419 | 1,404,984 | 345 | 976,746 (69.5%) | 249,131 (17.7%) | 102,151 (7.3%) | 76,724 (5.5%) | 232 (0.0%) |
| MS | 380 | 0 | 380 | 276,024 | 197 | 185,519 (67.2%) | 57,915 (21.0%) | 19,835 (7.2%) | 12,174 (4.4%) | 581 (0.2%) |
| **all** | **2,010** | **478** | **1,532** | **3,710,418** | **372** | **2,556,553 (68.9%)** | **738,500 (19.9%)** | **253,512 (6.8%)** | **160,060 (4.3%)** | **1,793 (0.05%)** |

The 478 wave32 program records are CS 234 and PS 244; all VS and MS programs are wave64
(`title-shader-census.md` section 3, reproduced here). Forty of the 785 PS programs are the
sample-mask twins (§1.1), so the corpus counts them as separate pixel programs, exactly as the
saved run does.

### 3.2 The complete table: all 372 opcodes that occur

Counts are instructions over the 2,010 programs. `st` is the support status of section 2 and
`evidence` is the repository site where the opcode's name enters the translation (the handler arm,
prefix test or the structural/dropped/refusal/marker site). The per-stage split, the wave32/wave64
split and the number of programs containing each opcode are in the out-of-tree CSV.

| opcode | VS | PS | CS | MS | total | st | evidence |
|---|---:|---:|---:|---:|---:|---|---|
| `v_mul_legacy_f32` | 4170 | 340040 | 165357 | 27973 | 537,540 | T | `lower.rs:9212` |
| `v_fmac_f32` | 2965 | 186791 | 110576 | 29501 | 329,833 | A | `lower.rs:9227` |
| `v_fma_f32` | 1777 | 141218 | 74027 | 9197 | 226,219 | A | `lower.rs:9227` |
| `v_mov_b32` | 1991 | 107980 | 92160 | 11404 | 213,535 | T | `lower.rs:3045` |
| `s_waitcnt` | 1704 | 96557 | 73848 | 16234 | 188,343 | D | `ir.rs:1482` |
| `v_add_f32` | 906 | 70989 | 49218 | 6938 | 128,051 | T | `lower.rs:9212` |
| `s_mov_b32` | 883 | 70685 | 45477 | 5732 | 122,777 | T | `lower.rs:3043` |
| `v_sub_f32` | 881 | 79677 | 36251 | 4651 | 121,460 | T | `lower.rs:9212` |
| `v_cndmask_b32` | 985 | 55646 | 44982 | 9480 | 111,093 | T | `lower.rs:946` |
| `s_cbranch_execz` | 289 | 30576 | 30925 | 3499 | 65,289 | S | `ir.rs:1587` |
| `s_mov_b64` | 599 | 26797 | 29226 | 5506 | 62,128 | T | `lower.rs:3044` |
| `s_load_dwordx4` | 586 | 29819 | 20788 | 5138 | 56,331 | T | `lower.rs:7321` |
| `v_and_b32` | 645 | 27141 | 18658 | 5489 | 51,933 | T | `lower.rs:10864` |
| `v_rcp_f32` | 413 | 31986 | 16921 | 712 | 50,032 | A | `lower.rs:9429` |
| `s_nop` | 215 | 24280 | 21640 | 1761 | 47,896 | D | `ir.rs:1481` |
| `s_buffer_load_dword` | 349 | 22301 | 11857 | 3743 | 38,250 | T | `lower.rs:7321` |
| `s_and_b32` | 121 | 12457 | 15102 | 9185 | 36,865 | T | `lower.rs:7048` |
| `s_add_i32` | 407 | 13399 | 18076 | 4857 | 36,739 | T | `lower.rs:6967` |
| `v_max_f32` | 161 | 19952 | 13464 | 1030 | 34,607 | T | `lower.rs:9213` |
| `v_mul_f32` | 77 | 21271 | 9488 | 1797 | 32,633 | T | `lower.rs:9212` |
| `s_load_dwordx8` | 156 | 21441 | 9364 | 740 | 31,701 | T | `lower.rs:7321` |
| `v_add_nc_u32` | 334 | 9616 | 17293 | 3020 | 30,263 | T | `lower.rs:10864` |
| `v_fma_mix_f32` | 243 | 13358 | 15305 | 1204 | 30,110 | A | `lower.rs:9227` |
| `s_buffer_load_dwordx4` | 440 | 14052 | 10749 | 3861 | 29,102 | T | `lower.rs:7321` |
| `v_mul_lo_u32` | 179 | 1506 | 23536 | 891 | 26,112 | T | `lower.rs:10865` |
| `v_cmp_lt_f32` | 135 | 14698 | 9656 | 669 | 25,158 | T | `lower.rs:8925` |
| `v_lshrrev_b32` | 298 | 13571 | 8206 | 2775 | 24,850 | T | `lower.rs:10889` |
| `s_or_b32` | 44 | 5613 | 16425 | 2468 | 24,550 | T | `lower.rs:7048` |
| `v_subrev_f32` | 272 | 12651 | 8444 | 1832 | 23,199 | T | `lower.rs:9212` |
| `v_rsq_f32` | 191 | 15899 | 5051 | 1604 | 22,745 | T | `lower.rs:9435` |
| `s_cmp_eq_u32` | 132 | 7615 | 8911 | 3213 | 19,871 | T | `lower.rs:6362` |
| `v_cmp_eq_u32` | 159 | 9918 | 8475 | 1300 | 19,852 | T | `lower.rs:6588` |
| `v_cvt_f32_u32` | 631 | 9823 | 6316 | 2692 | 19,462 | T | `lower.rs:9484` |
| `v_sqrt_f32` | 60 | 13905 | 4788 | 439 | 19,192 | T | `lower.rs:9435` |
| `image_sample_lz` | 151 | 10268 | 7997 | 599 | 19,015 | T | `lower.rs:12079` |
| `v_cvt_u32_f32` | 380 | 11482 | 5694 | 1104 | 18,660 | T | `lower.rs:9459` |
| `v_cvt_f32_ubyte0` | 253 | 12908 | 4113 | 1037 | 18,311 | T | `lower.rs:9484` |
| `s_lshl_b32` | 73 | 8048 | 5852 | 3627 | 17,600 | T | `lower.rs:7066` |
| `v_readfirstlane_b32` | 386 | 7098 | 6832 | 3076 | 17,392 | A | `lower.rs:9908` |
| `v_cmp_gt_f32` | 90 | 7692 | 7925 | 458 | 16,165 | T | `lower.rs:8925` |
| `s_cbranch_scc1` | 62 | 5554 | 8403 | 1826 | 15,845 | S | `ir.rs:1585` |
| `s_lshr_b32` | 84 | 5235 | 4475 | 5617 | 15,411 | T | `lower.rs:2571` |
| `s_andn2_b64` | 149 | 6487 | 7519 | 1170 | 15,325 | T | `lower.rs:6856` |
| `v_nop` | 450 | 7343 | 5986 | 1460 | 15,239 | D | `ir.rs:1496` |
| `s_cbranch_vccnz` | 48 | 8173 | 5326 | 1488 | 15,035 | S | `ir.rs:1586` |
| `image_load` | 34 | 10317 | 4511 | 153 | 15,015 | T | `lower.rs:12088` |
| `v_cmpx_eq_u32` | 127 | 5571 | 8440 | 560 | 14,698 | T | `lower.rs:5767` |
| `v_mad_u32_u24` | 207 | 10434 | 1211 | 2705 | 14,557 | T | `lower.rs:11020` |
| `s_and_saveexec_b64` | 102 | 5441 | 7591 | 1377 | 14,511 | S | `structure.rs:1150` |
| `s_branch` | 117 | 5629 | 6553 | 2038 | 14,337 | S | `ir.rs:1585` |
| `s_movk_i32` | 73 | 7779 | 5890 | 533 | 14,275 | T | `lower.rs:6945` |
| `buffer_load_dword` | 355 | 8425 | 3152 | 1895 | 13,827 | A | `lower.rs:12885` |
| `s_buffer_load_dwordx2` | 104 | 6974 | 5289 | 1359 | 13,726 | T | `lower.rs:7321` |
| `v_mad_f32` | 37 | 9570 | 3594 | 442 | 13,643 | T | `lower.rs:9403` |
| `s_and_b64` | 105 | 6674 | 4633 | 2205 | 13,617 | T | `lower.rs:6856` |
| `v_mac_f32` | 128 | 7159 | 4376 | 1924 | 13,587 | T | `lower.rs:9377` |
| `v_cmp_le_f32` | 84 | 6002 | 5086 | 1936 | 13,108 | T | `lower.rs:8925` |
| `v_cvt_f32_f16` | 68 | 10070 | 2548 | 109 | 12,795 | T | `lower.rs:9614` |
| `s_or_b64` | 49 | 3228 | 7144 | 2084 | 12,505 | T | `lower.rs:6856` |
| `s_andn2_b32` | 0 | 5748 | 5621 | 0 | 11,369 | T | `lower.rs:7048` |
| `v_exp_f32` | 24 | 7300 | 3560 | 52 | 10,936 | T | `lower.rs:9435` |
| `v_or_b32` | 22 | 2351 | 8436 | 98 | 10,907 | T | `lower.rs:5790` |
| `s_and_saveexec_b32` | 0 | 6329 | 3957 | 0 | 10,286 | S | `structure.rs:1150` |
| `v_lshlrev_b32` | 248 | 3703 | 4294 | 1591 | 9,836 | T | `lower.rs:10889` |
| `v_bfe_u32` | 118 | 4160 | 3350 | 2110 | 9,738 | T | `lower.rs:10959` |
| `s_mul_i32` | 261 | 1496 | 6526 | 1421 | 9,704 | T | `lower.rs:7008` |
| `v_min_f32` | 57 | 4058 | 5365 | 45 | 9,525 | T | `lower.rs:9213` |
| `v_cmpx_lt_f32` | 50 | 4818 | 4102 | 92 | 9,062 | T | `lower.rs:8925` |
| `v_xor_b32` | 132 | 6107 | 2018 | 506 | 8,763 | T | `lower.rs:10864` |
| `s_cbranch_scc0` | 28 | 2483 | 5005 | 476 | 7,992 | S | `ir.rs:1585` |
| `v_med3_f32` | 13 | 5237 | 2501 | 59 | 7,810 | T | `lower.rs:9413` |
| `ds_swizzle_b32` | 0 | 7348 | 374 | 0 | 7,722 | T | `lower.rs:5862` |
| `buffer_load_format_x` | 12 | 270 | 6936 | 349 | 7,567 | A | `lower.rs:7723` |
| `s_cselect_b32` | 11 | 3018 | 3843 | 466 | 7,338 | T | `lower.rs:6950` |
| `buffer_load_dwordx4` | 48 | 380 | 4469 | 2415 | 7,312 | A | `lower.rs:12885` |
| `v_cmpx_ne_u32` | 42 | 4439 | 2709 | 116 | 7,306 | T | `lower.rs:11280` |
| `s_cselect_b64` | 77 | 2011 | 2217 | 2892 | 7,197 | T | `lower.rs:6929` |
| `v_cmp_ne_u32` | 34 | 4336 | 2586 | 120 | 7,076 | T | `lower.rs:8925` |
| `v_fract_f32` | 113 | 5726 | 1072 | 123 | 7,034 | T | `lower.rs:9435` |
| `v_cvt_f32_i32` | 115 | 3767 | 2269 | 405 | 6,556 | T | `lower.rs:9484` |
| `v_log_f32` | 21 | 4237 | 2230 | 49 | 6,537 | T | `lower.rs:9435` |
| `v_cvt_f32_ubyte1` | 19 | 5180 | 1033 | 287 | 6,519 | T | `lower.rs:9484` |
| `s_cmp_lg_u32` | 33 | 2441 | 2775 | 1126 | 6,375 | T | `lower.rs:6362` |
| `s_brev_b32` | 8 | 1760 | 4349 | 69 | 6,186 | T | `lower.rs:6955` |
| `exp` | 551 | 2258 | 0 | 3370 | 6,179 | A | `lower.rs:13403` |
| `s_buffer_load_dwordx8` | 41 | 3706 | 1941 | 432 | 6,120 | T | `lower.rs:7321` |
| `v_cvt_f32_ubyte2` | 18 | 4781 | 963 | 137 | 5,899 | T | `lower.rs:9485` |
| `s_xor_b64` | 27 | 1478 | 3765 | 612 | 5,882 | T | `lower.rs:6575` |
| `v_interp_p1_f32` | 0 | 5809 | 0 | 0 | 5,809 | A | `lower.rs:2833` |
| `v_interp_p2_f32` | 0 | 5809 | 0 | 0 | 5,809 | A | `lower.rs:2833` |
| `v_or3_b32` | 17 | 1193 | 4090 | 392 | 5,692 | T | `lower.rs:10900` |
| `s_cbranch_vccz` | 40 | 1247 | 4038 | 197 | 5,522 | S | `ir.rs:1586` |
| `v_lshl_add_u32` | 74 | 507 | 3217 | 1293 | 5,091 | T | `lower.rs:10899` |
| `v_cvt_i32_f32` | 83 | 3163 | 1725 | 47 | 5,018 | T | `lower.rs:9459` |
| `image_sample` | 0 | 4840 | 111 | 0 | 4,951 | A | `lower.rs:12339` |
| `s_add_u32` | 49 | 1772 | 2930 | 168 | 4,919 | T | `lower.rs:6967` |
| `s_bfe_u32` | 38 | 1467 | 2130 | 1168 | 4,803 | T | `lower.rs:2570` |
| `v_cmp_lg_f32` | 32 | 2784 | 1683 | 100 | 4,599 | T | `lower.rs:8925` |
| `v_add3_u32` | 25 | 175 | 4217 | 176 | 4,593 | T | `lower.rs:10900` |
| `v_min_u32` | 4 | 3700 | 613 | 64 | 4,381 | T | `lower.rs:10972` |
| `v_cvt_f32_ubyte3` | 3 | 3251 | 846 | 96 | 4,196 | T | `lower.rs:9485` |
| `v_trunc_f32` | 59 | 2417 | 1007 | 586 | 4,069 | T | `lower.rs:9436` |
| `s_buffer_load_dwordx16` | 81 | 642 | 2619 | 667 | 4,009 | T | `lower.rs:7321` |
| `v_cmpx_gt_f32` | 14 | 2434 | 1502 | 42 | 3,992 | T | `lower.rs:8925` |
| `v_max3_f32` | 14 | 1150 | 2712 | 108 | 3,984 | T | `lower.rs:9413` |
| `image_sample_l` | 6 | 3186 | 732 | 38 | 3,962 | T | `lower.rs:12079` |
| `v_floor_f32` | 68 | 2961 | 802 | 9 | 3,840 | T | `lower.rs:9436` |
| `v_cmp_eq_f32` | 23 | 2329 | 1295 | 108 | 3,755 | T | `lower.rs:8925` |
| `v_cmp_class_f32` | 16 | 2830 | 873 | 0 | 3,719 | T | `lower.rs:8925` |
| `v_sub_nc_u32` | 132 | 1364 | 1791 | 378 | 3,665 | T | `lower.rs:10864` |
| `v_cmp_le_u32` | 176 | 932 | 952 | 1584 | 3,644 | T | `lower.rs:8925` |
| `s_xor_b32` | 5 | 1997 | 1479 | 34 | 3,515 | T | `lower.rs:6575` |
| `v_cvt_pkrtz_f16_f32` | 0 | 3402 | 0 | 0 | 3,402 | T | `lower.rs:9571` |
| `v_lshl_or_b32` | 14 | 1965 | 1359 | 30 | 3,368 | T | `lower.rs:10899` |
| `v_cmp_ge_f32` | 9 | 1567 | 1658 | 55 | 3,289 | T | `lower.rs:8925` |
| `v_cmpx_lg_f32` | 6 | 1678 | 1230 | 281 | 3,195 | T | `lower.rs:11280` |
| `v_readlane_b32` | 0 | 799 | 2376 | 4 | 3,179 | T | `lower.rs:1268` |
| `v_cvt_f16_f32` | 22 | 758 | 1277 | 1003 | 3,060 | A | `lower.rs:10434` |
| `v_fmaak_f32` | 18 | 2111 | 766 | 78 | 2,973 | A | `lower.rs:9227` |
| `buffer_load_dwordx3` | 116 | 808 | 1623 | 361 | 2,908 | A | `lower.rs:12885` |
| `v_cmpx_lt_i32` | 2 | 162 | 2653 | 54 | 2,871 | T | `lower.rs:11280` |
| `v_sin_f32` | 15 | 1790 | 790 | 241 | 2,836 | A | `lower.rs:4211` |
| `v_interp_p1ll_f16` | 0 | 2631 | 0 | 0 | 2,631 | A | `lower.rs:2833` |
| `v_interp_p2_f16` | 0 | 2631 | 0 | 0 | 2,631 | A | `lower.rs:2833` |
| `buffer_load_dwordx2` | 52 | 246 | 1111 | 1113 | 2,522 | A | `lower.rs:12885` |
| `v_cubema_f32` | 1 | 2084 | 418 | 0 | 2,503 | T | `lower.rs:9020` |
| `v_cubesc_f32` | 1 | 2084 | 418 | 0 | 2,503 | T | `lower.rs:9020` |
| `v_cubetc_f32` | 1 | 2084 | 418 | 0 | 2,503 | T | `lower.rs:9020` |
| `v_cubeid_f32` | 0 | 2071 | 417 | 0 | 2,488 | T | `lower.rs:9020` |
| `s_addc_u32` | 39 | 36 | 2233 | 168 | 2,476 | T | `lower.rs:7002` |
| `s_cmp_lt_i32` | 0 | 180 | 2210 | 47 | 2,437 | T | `lower.rs:6717` |
| `image_store` | 0 | 768 | 1638 | 0 | 2,406 | A | `lower.rs:11993` |
| `s_endpgm` | 192 | 956 | 795 | 380 | 2,323 | S | `gfx10/mod.rs:154` |
| `v_mad_legacy_f32` | 16 | 1380 | 701 | 81 | 2,178 | T | `lower.rs:9403` |
| `s_cbranch_execnz` | 47 | 1079 | 930 | 116 | 2,172 | S | `ir.rs:1587` |
| `s_cmp_gt_i32` | 5 | 71 | 1952 | 45 | 2,073 | T | `lower.rs:6717` |
| `v_cmp_gt_u32` | 10 | 415 | 794 | 792 | 2,011 | T | `lower.rs:8925` |
| `s_inst_prefetch` | 192 | 785 | 653 | 380 | 2,010 | D | `ir.rs:1488` |
| `v_rcp_iflag_f32` | 125 | 1043 | 526 | 246 | 1,940 | A | `lower.rs:9429` |
| `s_getpc_b64` | 21 | 23 | 1639 | 112 | 1,795 | T | `lower.rs:6632` |
| `s_setreg_imm32_b32` | 12 | 927 | 232 | 581 | 1,752 | R | `lower.rs:6623` |
| `v_subrev_nc_u32` | 179 | 574 | 561 | 419 | 1,733 | T | `lower.rs:10865` |
| `v_cmpx_gt_i32` | 5 | 9 | 1399 | 221 | 1,634 | T | `lower.rs:11280` |
| `v_cmpx_gt_u32` | 6 | 388 | 597 | 640 | 1,631 | T | `lower.rs:11280` |
| `s_cmp_lt_u32` | 0 | 624 | 225 | 771 | 1,620 | T | `lower.rs:6717` |
| `v_cos_f32` | 13 | 621 | 766 | 220 | 1,620 | A | `lower.rs:4211` |
| `v_add_co_ci_u32` | 7 | 527 | 907 | 112 | 1,553 | T | `lower.rs:9666` |
| `ds_write2_b32` | 0 | 0 | 1541 | 0 | 1,541 | T | `lower.rs:1255` |
| `v_and_or_b32` | 13 | 447 | 897 | 150 | 1,507 | T | `lower.rs:10899` |
| `v_ashrrev_i32` | 4 | 1185 | 284 | 13 | 1,486 | T | `lower.rs:10889` |
| `ds_read2_b32` | 0 | 0 | 1445 | 0 | 1,445 | T | `lower.rs:5844` |
| `v_mul_hi_u32` | 114 | 435 | 623 | 228 | 1,400 | T | `lower.rs:10983` |
| `s_setpc_b64` | 0 | 0 | 1386 | 0 | 1,386 | S | `gfx10/mod.rs:160` |
| `v_pack_b32_f16` | 10 | 269 | 238 | 864 | 1,381 | T | `lower.rs:9589` |
| `s_sub_i32` | 94 | 277 | 720 | 262 | 1,353 | T | `lower.rs:6987` |
| `v_permlanex16_b32` | 0 | 594 | 700 | 1 | 1,295 | T | `lower.rs:9699` |
| `image_sample_c_lz` | 2 | 549 | 737 | 0 | 1,288 | T | `lower.rs:12081` |
| `image_sample_d` | 0 | 1268 | 0 | 0 | 1,268 | A | `lower.rs:12401` |
| `v_madak_f32` | 2 | 793 | 445 | 1 | 1,241 | T | `lower.rs:9403` |
| `v_min3_f32` | 4 | 79 | 1149 | 0 | 1,232 | T | `lower.rs:9413` |
| `v_max_u32` | 4 | 1006 | 211 | 2 | 1,223 | T | `lower.rs:10972` |
| `v_cmpx_le_f32` | 12 | 561 | 632 | 7 | 1,212 | T | `lower.rs:8925` |
| `v_add_co_u32` | 7 | 414 | 675 | 112 | 1,208 | T | `lower.rs:9666` |
| `buffer_store_dword` | 15 | 0 | 1114 | 0 | 1,129 | T | `lower.rs:12737` |
| `global_load_dword` | 3 | 16 | 992 | 112 | 1,123 | T | `lower.rs:3540` |
| `s_mul_hi_u32` | 90 | 395 | 361 | 266 | 1,112 | T | `lower.rs:7017` |
| `s_andn2_wrexec_b64` | 35 | 894 | 161 | 16 | 1,106 | S | `structure.rs:1150` |
| `s_addk_i32` | 13 | 451 | 484 | 138 | 1,086 | T | `lower.rs:6648` |
| `v_bcnt_u32_b32` | 0 | 758 | 220 | 83 | 1,061 | T | `lower.rs:11013` |
| `v_lshlrev_b64` | 4 | 417 | 607 | 0 | 1,028 | T | `lower.rs:8999` |
| `v_fma_mixlo_f16` | 0 | 81 | 54 | 890 | 1,025 | A | `lower.rs:9541` |
| `s_cmp_gt_u32` | 0 | 446 | 277 | 285 | 1,008 | T | `lower.rs:6717` |
| `s_cmp_ge_u32` | 4 | 277 | 638 | 49 | 968 | T | `lower.rs:6717` |
| `v_rndne_f32` | 6 | 553 | 383 | 23 | 965 | T | `lower.rs:9436` |
| `v_bfi_b32` | 0 | 624 | 321 | 12 | 957 | T | `lower.rs:10964` |
| `s_barrier` | 0 | 0 | 185 | 760 | 945 | S | `lower.rs:6422` |
| `v_writelane_b32` | 0 | 139 | 799 | 2 | 940 | T | `lower.rs:1268` |
| `s_andn2_wrexec_b32` | 0 | 185 | 747 | 0 | 932 | S | `structure.rs:1150` |
| `s_wqm_b64` | 0 | 895 | 22 | 0 | 917 | S | `structure.rs:45` |
| `s_or_saveexec_b32` | 0 | 569 | 317 | 0 | 886 | S | `structure.rs:1150` |
| `v_perm_b32` | 14 | 26 | 378 | 420 | 838 | T | `lower.rs:11105` |
| `v_mbcnt_lo_u32_b32` | 0 | 25 | 412 | 380 | 817 | T | `lower.rs:11227` |
| `image_gather4_lz` | 29 | 301 | 418 | 38 | 786 | T | `lower.rs:12087` |
| `s_cmp_le_u32` | 3 | 11 | 684 | 88 | 786 | T | `lower.rs:6717` |
| `s_load_dword` | 16 | 13 | 692 | 56 | 777 | T | `lower.rs:3745` |
| `buffer_atomic_add` | 0 | 0 | 772 | 0 | 772 | T | `lower.rs:772` |
| `s_lshl_b64` | 2 | 12 | 753 | 0 | 767 | T | `lower.rs:6889` |
| `s_ashr_i32` | 2 | 16 | 728 | 8 | 754 | T | `lower.rs:7066` |
| `v_cmpx_lt_u32` | 1 | 450 | 71 | 172 | 694 | T | `lower.rs:11280` |
| `v_mbcnt_hi_u32_b32` | 0 | 8 | 275 | 380 | 663 | T | `lower.rs:11227` |
| `v_med3_i32` | 0 | 178 | 476 | 0 | 654 | T | `lower.rs:11075` |
| `s_ff1_i32_b32` | 1 | 230 | 419 | 0 | 650 | T | `lower.rs:7031` |
| `tbuffer_load_format_xy` | 0 | 0 | 54 | 562 | 616 | A | `lower.rs:7723` |
| `tbuffer_load_format_xyzw` | 1 | 0 | 80 | 533 | 614 | A | `lower.rs:7723` |
| `v_cmpx_ge_f32` | 2 | 298 | 307 | 3 | 610 | T | `lower.rs:8925` |
| `buffer_store_format_xyzw` | 0 | 16 | 571 | 0 | 587 | A | `lower.rs:13122` |
| `v_ceil_f32` | 0 | 211 | 364 | 0 | 575 | T | `lower.rs:9436` |
| `v_cmp_nlt_f32` | 0 | 279 | 279 | 0 | 558 | T | `lower.rs:8925` |
| `v_cmp_lt_i32` | 0 | 37 | 518 | 0 | 555 | T | `lower.rs:8925` |
| `ds_read_b32` | 0 | 0 | 514 | 0 | 514 | T | `lower.rs:85` |
| `buffer_load_format_xyz` | 0 | 15 | 217 | 264 | 496 | A | `lower.rs:7723` |
| `v_mul_u32_u24` | 4 | 6 | 477 | 0 | 487 | T | `lower.rs:10931` |
| `v_bfrev_b32` | 0 | 15 | 88 | 382 | 485 | T | `lower.rs:11008` |
| `ds_write_b32` | 0 | 0 | 477 | 0 | 477 | T | `lower.rs:1255` |
| `v_max_i32` | 8 | 334 | 134 | 0 | 476 | T | `lower.rs:10972` |
| `s_bcnt1_i32_b32` | 2 | 151 | 322 | 0 | 475 | T | `lower.rs:7031` |
| `v_cmp_lt_u32` | 75 | 93 | 289 | 0 | 457 | T | `lower.rs:8925` |
| `buffer_store_dwordx3` | 0 | 0 | 441 | 0 | 441 | T | `lower.rs:12737` |
| `v_cmp_gt_i32` | 8 | 103 | 299 | 24 | 434 | T | `lower.rs:8925` |
| `v_interp_mov_f32` | 0 | 413 | 0 | 0 | 413 | A | `lower.rs:2833` |
| `s_or_saveexec_b64` | 0 | 25 | 372 | 1 | 398 | S | `structure.rs:1150` |
| `v_add_lshl_u32` | 4 | 0 | 230 | 162 | 396 | T | `lower.rs:10899` |
| `v_cmp_nle_f32` | 8 | 151 | 174 | 49 | 382 | T | `lower.rs:8925` |
| `s_sendmsg` | 0 | 0 | 0 | 380 | 380 | A | `lower.rs:5348` |
| `s_bfe_i32` | 32 | 20 | 66 | 260 | 378 | T | `lower.rs:7040` |
| `v_cmp_neq_f32` | 0 | 299 | 61 | 11 | 371 | T | `lower.rs:8925` |
| `v_add_f16` | 0 | 80 | 281 | 0 | 361 | A | `lower.rs:10477` |
| `s_not_b32` | 0 | 180 | 30 | 148 | 358 | T | `lower.rs:6962` |
| `s_mulk_i32` | 0 | 141 | 127 | 88 | 356 | T | `lower.rs:6648` |
| `v_bfe_i32` | 0 | 0 | 355 | 0 | 355 | T | `lower.rs:10959` |
| `v_min_i32` | 10 | 179 | 138 | 0 | 327 | T | `lower.rs:10972` |
| `buffer_store_dwordx2` | 0 | 0 | 318 | 0 | 318 | T | `lower.rs:12737` |
| `v_cmpx_eq_i32` | 0 | 0 | 294 | 0 | 294 | T | `lower.rs:724` |
| `v_cmpx_nge_f32` | 0 | 265 | 2 | 0 | 267 | T | `lower.rs:11280` |
| `buffer_store_dwordx4` | 0 | 0 | 262 | 0 | 262 | T | `lower.rs:12737` |
| `v_ffbl_b32` | 4 | 40 | 215 | 0 | 259 | T | `lower.rs:11221` |
| `s_ff1_i32_b64` | 0 | 3 | 240 | 0 | 243 | T | `lower.rs:6837` |
| `s_bcnt1_i32_b64` | 0 | 9 | 217 | 1 | 227 | T | `lower.rs:6821` |
| `buffer_load_format_d16_x` | 0 | 0 | 223 | 0 | 223 | A | `lower.rs:7723` |
| `v_cmp_ge_u32` | 8 | 0 | 68 | 147 | 223 | T | `lower.rs:8925` |
| `v_min3_u32` | 8 | 0 | 214 | 0 | 222 | T | `lower.rs:11075` |
| `v_xad_u32` | 6 | 40 | 158 | 10 | 214 | T | `lower.rs:10900` |
| `v_med3_u32` | 0 | 0 | 213 | 0 | 213 | T | `lower.rs:11076` |
| `v_lshrrev_b16` | 0 | 210 | 2 | 0 | 212 | T | `lower.rs:10380` |
| `v_cmpx_eq_f32` | 0 | 65 | 138 | 8 | 211 | T | `lower.rs:11280` |
| `v_cmp_eq_u64` | 0 | 2 | 16 | 188 | 206 | T | `lower.rs:8925` |
| `v_cvt_pk_u8_f32` | 12 | 136 | 55 | 0 | 203 | T | `lower.rs:11200` |
| `v_max3_u32` | 8 | 0 | 194 | 0 | 202 | T | `lower.rs:11075` |
| `v_pk_fma_f16` | 10 | 58 | 134 | 0 | 202 | A | `lower.rs:10725` |
| `s_cmpk_lg_i32` | 0 | 18 | 174 | 0 | 192 | T | `lower.rs:6943` |
| `v_cmpx_ngt_f32` | 0 | 121 | 69 | 2 | 192 | T | `lower.rs:8925` |
| `buffer_load_format_xyzw` | 1 | 104 | 9 | 72 | 186 | A | `lower.rs:7723` |
| `v_mul_i32_i24` | 0 | 0 | 185 | 0 | 185 | T | `lower.rs:10931` |
| `s_wqm_b32` | 0 | 167 | 11 | 0 | 178 | S | `structure.rs:45` |
| `v_mul_f16` | 0 | 166 | 12 | 0 | 178 | A | `lower.rs:10477` |
| `v_cmpx_ge_i32` | 0 | 150 | 27 | 0 | 177 | T | `lower.rs:11280` |
| `v_cmpx_neq_f32` | 0 | 143 | 19 | 14 | 176 | T | `lower.rs:8925` |
| `v_pk_mul_f16` | 0 | 46 | 128 | 0 | 174 | A | `lower.rs:10788` |
| `global_load_dwordx2` | 0 | 16 | 157 | 0 | 173 | T | `lower.rs:3540` |
| `v_cmp_le_i32` | 0 | 83 | 88 | 0 | 171 | T | `lower.rs:8925` |
| `s_bfm_b32` | 0 | 138 | 19 | 0 | 157 | T | `lower.rs:7137` |
| `v_cmpx_le_i32` | 0 | 150 | 6 | 0 | 156 | T | `lower.rs:11280` |
| `v_movrels_b32` | 12 | 0 | 138 | 6 | 156 | T | `lower.rs:9078` |
| `s_cmp_eq_u64` | 0 | 137 | 12 | 0 | 149 | T | `lower.rs:6362` |
| `buffer_store_format_d16_xyzw` | 0 | 0 | 146 | 0 | 146 | A | `lower.rs:13122` |
| `v_fmac_f16` | 4 | 124 | 17 | 0 | 145 | A | `lower.rs:10477` |
| `s_sub_u32` | 0 | 0 | 137 | 0 | 137 | T | `lower.rs:6987` |
| `s_subb_u32` | 0 | 0 | 137 | 0 | 137 | T | `lower.rs:7002` |
| `s_cmpk_eq_i32` | 0 | 108 | 9 | 12 | 129 | T | `lower.rs:6943` |
| `s_min_u32` | 0 | 2 | 51 | 74 | 127 | T | `lower.rs:7083` |
| `tbuffer_load_format_xyz` | 0 | 0 | 0 | 123 | 123 | A | `lower.rs:7723` |
| `v_cmp_ngt_f32` | 0 | 14 | 106 | 2 | 122 | T | `lower.rs:8925` |
| `v_cmp_nge_f32` | 2 | 23 | 84 | 2 | 111 | T | `lower.rs:8925` |
| `s_cmp_ge_i32` | 0 | 30 | 67 | 3 | 100 | T | `lower.rs:6717` |
| `image_gather4_l_o` | 0 | 0 | 99 | 0 | 99 | A | `lower.rs:12570` |
| `image_load_mip` | 0 | 14 | 85 | 0 | 99 | T | `lower.rs:12088` |
| `v_pk_add_f16` | 10 | 16 | 70 | 0 | 96 | A | `lower.rs:10788` |
| `buffer_load_format_xy` | 3 | 19 | 46 | 26 | 94 | A | `lower.rs:7723` |
| `image_get_lod` | 0 | 89 | 0 | 0 | 89 | T | `lower.rs:12083` |
| `s_flbit_i32_b32` | 1 | 3 | 84 | 0 | 88 | T | `lower.rs:7021` |
| `v_fma_mixhi_f16` | 0 | 0 | 6 | 82 | 88 | A | `lower.rs:9541` |
| `s_cmpk_gt_i32` | 0 | 0 | 87 | 0 | 87 | T | `lower.rs:6943` |
| `s_max_i32` | 5 | 0 | 75 | 0 | 80 | T | `lower.rs:7083` |
| `v_fma_f16` | 0 | 58 | 16 | 0 | 74 | A | `lower.rs:10477` |
| `s_bitset1_b32` | 0 | 5 | 45 | 21 | 71 | T | `lower.rs:7102` |
| `image_sample_b` | 0 | 66 | 0 | 0 | 66 | A | `lower.rs:12339` |
| `global_load_dwordx4` | 1 | 3 | 57 | 0 | 61 | T | `lower.rs:3540` |
| `v_movreld_b32` | 0 | 4 | 56 | 0 | 60 | T | `lower.rs:9078` |
| `ds_read2st64_b32` | 0 | 0 | 58 | 0 | 58 | T | `lower.rs:5844` |
| `v_sub_f16` | 4 | 48 | 6 | 0 | 58 | A | `lower.rs:10477` |
| `buffer_load_format_d16_xyzw` | 0 | 0 | 56 | 0 | 56 | A | `lower.rs:7723` |
| `global_load_dwordx3` | 1 | 0 | 55 | 0 | 56 | T | `lower.rs:3540` |
| `ds_write2st64_b32` | 0 | 0 | 53 | 0 | 53 | T | `lower.rs:5844` |
| `ds_wrxchg_rtn_b32` | 0 | 0 | 53 | 0 | 53 | T | `lower.rs:5844` |
| `s_lshr_b64` | 0 | 0 | 53 | 0 | 53 | T | `lower.rs:6889` |
| `v_cmpx_le_u32` | 0 | 12 | 40 | 0 | 52 | T | `lower.rs:11280` |
| `image_gather4_lz_o` | 0 | 0 | 49 | 0 | 49 | T | `lower.rs:12087` |
| `buffer_atomic_or` | 0 | 41 | 7 | 0 | 48 | T | `lower.rs:777` |
| `v_add_f64` | 0 | 0 | 48 | 0 | 48 | T | `lower.rs:8972` |
| `v_cmpx_lt_f16` | 0 | 46 | 0 | 0 | 46 | T | `lower.rs:11280` |
| `v_alignbit_b32` | 2 | 16 | 24 | 0 | 42 | T | `lower.rs:10987` |
| `image_atomic_or` | 0 | 30 | 11 | 0 | 41 | T | `lower.rs:3079` |
| `image_atomic_umax` | 0 | 36 | 5 | 0 | 41 | T | `lower.rs:3084` |
| `s_swappc_b64` | 41 | 0 | 0 | 0 | 41 | R | `lower.rs:6623` |
| `v_cmpx_ge_u32` | 0 | 34 | 6 | 1 | 41 | T | `lower.rs:11280` |
| `image_get_resinfo` | 0 | 4 | 36 | 0 | 40 | T | `lower.rs:11835` |
| `image_bvh64_intersect_ray` | 0 | 0 | 37 | 0 | 37 | T | `lower.rs:11802` |
| `v_rcp_f16` | 0 | 14 | 21 | 0 | 35 | A | `lower.rs:10477` |
| `image_gather4_l` | 0 | 0 | 33 | 0 | 33 | A | `lower.rs:12570` |
| `image_sample_d_cl` | 0 | 33 | 0 | 0 | 33 | A | `lower.rs:12401` |
| `s_load_dwordx2` | 0 | 0 | 33 | 0 | 33 | T | `lower.rs:7321` |
| `ds_add_u32` | 0 | 0 | 32 | 0 | 32 | T | `lower.rs:1174` |
| `image_bvh_intersect_ray` | 0 | 0 | 32 | 0 | 32 | T | `lower.rs:11802` |
| `ds_min_u32` | 0 | 0 | 31 | 0 | 31 | T | `lower.rs:1173` |
| `v_cmp_lt_f16` | 0 | 23 | 7 | 0 | 30 | T | `lower.rs:8925` |
| `ds_max_u32` | 0 | 0 | 28 | 0 | 28 | T | `lower.rs:1174` |
| `v_rsq_f16` | 0 | 28 | 0 | 0 | 28 | A | `lower.rs:10477` |
| `ds_or_b32` | 0 | 0 | 27 | 0 | 27 | T | `lower.rs:1174` |
| `v_cmp_ne_u64` | 0 | 23 | 4 | 0 | 27 | T | `lower.rs:8925` |
| `ds_bpermute_b32` | 0 | 0 | 26 | 0 | 26 | T | `lower.rs:5933` |
| `image_atomic_umin` | 0 | 21 | 4 | 0 | 25 | T | `lower.rs:3083` |
| `s_abs_i32` | 0 | 0 | 25 | 0 | 25 | T | `lower.rs:7095` |
| `s_cmpk_eq_u32` | 0 | 24 | 1 | 0 | 25 | T | `lower.rs:6943` |
| `s_cmpk_lt_u32` | 0 | 0 | 25 | 0 | 25 | T | `lower.rs:6943` |
| `s_not_b64` | 0 | 24 | 0 | 0 | 24 | T | `lower.rs:6857` |
| `s_waitcnt_vscnt` | 0 | 0 | 24 | 0 | 24 | D | `ir.rs:1483` |
| `v_bfm_b32` | 1 | 17 | 6 | 0 | 24 | T | `lower.rs:11191` |
| `v_cmpx_gt_f16` | 0 | 16 | 8 | 0 | 24 | T | `lower.rs:11280` |
| `v_cmpx_nle_f32` | 0 | 21 | 3 | 0 | 24 | T | `lower.rs:11280` |
| `v_not_b32` | 0 | 0 | 24 | 0 | 24 | T | `lower.rs:10884` |
| `ds_read_u16` | 0 | 0 | 22 | 0 | 22 | T | `lower.rs:6058` |
| `buffer_atomic_smax` | 0 | 10 | 6 | 0 | 16 | T | `lower.rs:776` |
| `v_cmp_ge_i32` | 0 | 14 | 2 | 0 | 16 | T | `lower.rs:8925` |
| `buffer_atomic_smin` | 0 | 10 | 3 | 0 | 13 | T | `lower.rs:775` |
| `ds_add_rtn_u32` | 0 | 0 | 13 | 0 | 13 | T | `lower.rs:5844` |
| `s_min_i32` | 0 | 2 | 11 | 0 | 13 | T | `lower.rs:7083` |
| `s_cmp_le_i32` | 0 | 0 | 9 | 0 | 9 | T | `lower.rs:6717` |
| `s_cmpk_gt_u32` | 0 | 0 | 9 | 0 | 9 | T | `lower.rs:6943` |
| `v_cmp_gt_f16` | 0 | 9 | 0 | 0 | 9 | T | `lower.rs:11280` |
| `v_cmpx_ne_u64` | 0 | 0 | 9 | 0 | 9 | T | `lower.rs:11280` |
| `v_cmpx_eq_f16` | 0 | 8 | 0 | 0 | 8 | T | `lower.rs:11280` |
| `v_cvt_f32_f64` | 0 | 0 | 8 | 0 | 8 | T | `lower.rs:9478` |
| `v_med3_f16` | 0 | 8 | 0 | 0 | 8 | A | `lower.rs:10477` |
| `v_cmp_neq_f16` | 0 | 3 | 4 | 0 | 7 | T | `lower.rs:11280` |
| `buffer_atomic_umin` | 0 | 0 | 6 | 0 | 6 | T | `lower.rs:773` |
| `global_load_ushort` | 0 | 0 | 6 | 0 | 6 | A | `lower.rs:1811` |
| `v_ffbh_u32` | 4 | 0 | 0 | 2 | 6 | T | `lower.rs:9140` |
| `v_mad_i32_i24` | 0 | 0 | 6 | 0 | 6 | T | `lower.rs:11020` |
| `v_mul_hi_i32` | 0 | 3 | 3 | 0 | 6 | T | `lower.rs:10983` |
| `v_subrev_co_ci_u32` | 1 | 0 | 5 | 0 | 6 | T | `lower.rs:9667` |
| `v_xnor_b32` | 0 | 0 | 6 | 0 | 6 | T | `lower.rs:10878` |
| `buffer_atomic_umax` | 0 | 0 | 5 | 0 | 5 | T | `lower.rs:774` |
| `v_max_f16` | 0 | 0 | 5 | 0 | 5 | A | `lower.rs:10477` |
| `ds_write_b16` | 0 | 0 | 4 | 0 | 4 | T | `lower.rs:6058` |
| `image_atomic_add` | 0 | 3 | 1 | 0 | 4 | T | `lower.rs:3076` |
| `v_cmpx_ge_f16` | 0 | 4 | 0 | 0 | 4 | T | `lower.rs:11280` |
| `v_cmpx_nlt_f32` | 0 | 2 | 2 | 0 | 4 | T | `lower.rs:11280` |
| `v_exp_f16` | 0 | 0 | 4 | 0 | 4 | A | `lower.rs:10477` |
| `v_ffbh_i32` | 0 | 0 | 4 | 0 | 4 | T | `lower.rs:9140` |
| `v_pk_max_f16` | 0 | 0 | 4 | 0 | 4 | A | `lower.rs:10788` |
| `s_bitset0_b32` | 0 | 0 | 3 | 0 | 3 | T | `lower.rs:7102` |
| `v_cmp_eq_i32` | 0 | 0 | 3 | 0 | 3 | T | `lower.rs:6588` |
| `v_trunc_f16` | 0 | 0 | 3 | 0 | 3 | A | `lower.rs:10477` |
| `buffer_atomic_cmpswap` | 0 | 0 | 2 | 0 | 2 | T | `lower.rs:12737` |
| `s_max_u32` | 2 | 0 | 0 | 0 | 2 | T | `lower.rs:7083` |
| `tbuffer_load_format_x` | 0 | 0 | 0 | 2 | 2 | A | `lower.rs:7723` |
| `v_alignbyte_b32` | 0 | 0 | 2 | 0 | 2 | T | `lower.rs:10987` |
| `v_cos_f16` | 0 | 0 | 2 | 0 | 2 | T | `lower.rs:10370` |
| `v_pk_min_f16` | 0 | 0 | 2 | 0 | 2 | A | `lower.rs:10788` |
| `v_sin_f16` | 0 | 0 | 2 | 0 | 2 | T | `lower.rs:10369` |
| `v_swap_b32` | 0 | 0 | 2 | 0 | 2 | T | `lower.rs:9124` |
| `buffer_atomic_swap` | 0 | 0 | 1 | 0 | 1 | T | `lower.rs:12737` |
| `image_atomic_cmpswap` | 0 | 0 | 1 | 0 | 1 | T | `lower.rs:11802` |
| `s_cmp_lg_u64` | 0 | 1 | 0 | 0 | 1 | T | `lower.rs:6362` |
| `v_cmp_eq_u16` | 0 | 0 | 1 | 0 | 1 | T | `lower.rs:11280` |
| `v_cmp_le_f16` | 0 | 0 | 1 | 0 | 1 | T | `lower.rs:11280` |
| `v_cmpx_eq_u64` | 0 | 1 | 0 | 0 | 1 | T | `lower.rs:11280` |
| `v_cmpx_lt_u64` | 0 | 0 | 1 | 0 | 1 | T | `lower.rs:11280` |
| `v_cmpx_ne_u16` | 0 | 0 | 1 | 0 | 1 | T | `lower.rs:11280` |
| `v_min_f16` | 0 | 0 | 1 | 0 | 1 | A | `lower.rs:10477` |
| `v_sqrt_f16` | 0 | 0 | 1 | 0 | 1 | A | `lower.rs:10477` |
| `v_sub_co_ci_u32` | 1 | 0 | 0 | 0 | 1 | T | `lower.rs:9667` |

### 3.3 Shape of the population

- **The distribution is very long-tailed**: the top 8 opcodes are 50% of all instructions, the top
  32 are 75%, the top 72 are 90%, the top 105 are 95% and the top 176 are 99% of 3,710,418. 46
  opcodes occur fewer than 10 times and 108 fewer than 100 times.
- **157 opcodes occur in all four used stages; 97 occur in exactly one stage** (the most
  stage-specific families are the interpolators in PS, `s_sendmsg` in MS and the ray-intersection
  ops in CS).
- **Encodings by instruction count**: VOP2 1,280,317; VOP3 647,753 (this encoding also carries the
  VOPC/VOP2/VOP1 alias forms at their bases, `mod.rs:353-359`); VOP1 468,620; SOPP 368,089; SOP2
  234,885; SOP1 225,691; SMEM 180,049; VOPC 98,609; MIMG 49,380; MUBUF 38,937; SOPC 35,397; VOP3P
  31,701; SOPK 17,960; DS 12,046; VINTRP 12,031; EXP 6,179; GLOBAL 1,419; MTBUF 1,355.
- **Decoder breadth used**: 372 of the decoder's 1,233 table names, and 0 names missing from the
  tables. The unused names are ISA the early-game corpus does not compile (e.g. many DS forms, most
  SMEM/FLAT forms) - not decoder gaps.
- **Program sizes** (decoded instructions per program): CS min 11 / median 436 / max 88,862; MS min
  224 / median 571 / max 5,959; PS min 10 / median 1,648 / max 9,327; VS min 10 / median 77 / max
  5,320. The 88,862-instruction compute program is the largest single native program in the corpus.

## 4. Unsupported and partially supported opcodes, ranked

### 4.1 Refused at instruction level (R): 2 opcodes, 1,793 instructions

| opcode | instructions | stage split | site | what the layer does | risk |
|---|---:|---|---|---|---|
| `s_setreg_imm32_b32` | 1,752 | VS 12 / PS 927 / CS 232 / MS 581 | `lower.rs:6623-6630` | refused by name; result Missing, no side effect, program survives. The 1,752 sites decode to FLAT_SCRATCH_LO 541 (value 0) + FLAT_SCRATCH_HI 541 (value 1024) + HW_REG_MODE 670 (2-bit field at offset 2: 337 sites value 0, 333 value 3) - all three are hardware registers no host value presents | HIGH for the 670 MODE sites in 493 programs (24.5%): the float-mode field is not modelled, so denorm/round mode defaults are the host's; FLAT_SCRATCH is inert here because no flat/scratch instruction occurs in the corpus |
| `s_swappc_b64` | 41 | VS 41 / PS 0 / CS 0 / MS 0 | `lower.rs:6623-6630` | refused by name (vertex fetch call); the fetched results arrive as inputs | LOW on this evidence; verify a VS with the call against the reference picture |

Both names are in the same refusal at `lower.rs:6623-6630`. `s_version` (the fourth name there)
occurs nowhere in the corpus. What the 1,752 `s_setreg_imm32_b32` sites actually write was decoded
out of tree (`setreg.py`) with the repository's own SOPK field layout (`gfx10/fields.rs:227-245`)
and hardware-register split (`gfx10/sp3.rs:389-403`):

- **FLAT_SCRATCH_LO 541 sites, value 0; FLAT_SCRATCH_HI 541 sites, value 1024** - one pair in each of
  541 programs (MS 287, PS 173, CS 75, VS 6). Inert for this corpus: the census contains **no FLAT or
  SCRATCH instruction at all**, only `global_load_*` (1,419 instructions), so no flat-scratch
  address is ever read. SOURCE-CONFIRMED + EXPERIMENTALLY-VERIFIED (decode).
- **HW_REG_MODE 670 sites** (2-bit field at offset 2, size 2): 337 with value 0, 333 with value 3, in
  **493 programs** (PS 430, CS 56, MS 7 = 24.5% of all programs); 297 of them set value 0 and 218
  set value 3, 22 both. The sequences are either one write or a set-3/restore-0 pattern, i.e. a
  scoped mode change (INFERRED). The repository records the
  register as the float MODE and does not model it (`lower.rs:6271`; `emit/cost.rs:13-14`: the
  float lowering does not flush denormals). The field's precise meaning is **UNKNOWN** to this record -
  the repository names only the register id (`gfx10/sp3.rs:392`). This is the highest-value finding
  of the census: 24.5% of the title's programs change a hardware float-mode field the layer ignores,
  and 333 sites set it to 3 (the non-default value 0).

### 4.2 Dropped as no-effect (D): 5 opcodes, 253,512 instructions

| opcode | instructions | stage split | site | note |
|---|---:|---|---|---|
| `s_waitcnt` | 188,343 | VS 1704 / PS 96557 / CS 73848 / MS 16234 | `ir.rs:1482` | scheduling-only in the IR; ordering modelled by the layer's fence/barrier construction (INFERRED risk) |
| `s_nop` | 47,896 | VS 215 / PS 24280 / CS 21640 / MS 1761 | `ir.rs:1481` | no effect |
| `v_nop` | 15,239 | VS 450 / PS 7343 / CS 5986 / MS 1460 | `ir.rs:1496` | no effect |
| `s_inst_prefetch` | 2,010 | VS 192 / PS 785 / CS 653 / MS 380 | `ir.rs:1488` | no effect |
| `s_waitcnt_vscnt` | 24 | VS 0 / PS 0 / CS 24 / MS 0 | `ir.rs:1483` | scheduling-only, as s_waitcnt |

The dropped class is a deliberate model, not an omission: the IR's module note says scheduling-only
instructions become no instruction (`ir.rs:1-5`), and the order they would enforce is reconstructed
by the lowering's own fences and barriers - at `s_barrier` (`lower.rs:6422-6454`), before/after
ordered atomics (`lower.rs:6413-6418,6485-6487`), and in the LDS meeting machinery
(`emit/lds.rs`). `s_inst_prefetch` is exactly one per container (2,010 = 2,010 programs), i.e. the
compiler always emits it and it never does anything the layer needs.

### 4.3 Approximated (A): 61 opcodes, 738,500 instructions

| opcode | instructions | stage split | marker | divergence and reachability |
|---|---:|---|---|---|
| `v_fmac_f32` | 329,833 | 2,965/186,791/110,576/29,501 | `lower.rs:9227` | fused f32 multiply-add is DXIL FMad: the driver may round once or twice |
| `v_fma_f32` | 226,219 | 1,777/141,218/74,027/9,197 | `lower.rs:9227` | fused f32 multiply-add is DXIL FMad: the driver may round once or twice |
| `v_rcp_f32` | 50,032 | 413/31,986/16,921/712 | `lower.rs:9429` | hardware reciprocal is approximate (1 ULP); the lowering divides |
| `v_fma_mix_f32` | 30,110 | 243/13,358/15,305/1,204 | `lower.rs:9227` | fused f32 multiply-add is DXIL FMad: the driver may round once or twice |
| `v_readfirstlane_b32` | 17,392 | 386/7,098/6,832/3,076 | `lower.rs:9908` | where not every lane runs: refused unless VICTORY_FIRSTLANE_OWN=1, which takes the host half-wave's first lane (approximate for a differing value) |
| `buffer_load_dword` | 13,827 | 355/8,425/3,152/1,895 | `lower.rs:12885` | a CBV read per lane is taken to have a 16-byte stride |
| `buffer_load_format_x` | 7,567 | 12/270/6,936/349 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `buffer_load_dwordx4` | 7,312 | 48/380/4,469/2,415 | `lower.rs:12885` | a CBV read per lane is taken to have a 16-byte stride |
| `exp` | 6,179 | 551/2,258/0/3,370 | `lower.rs:13403` | position exports of clip/cull distances (pos1/pos2) only; colour/depth exports exact |
| `v_interp_p1_f32` | 5,809 | 0/5,809/0/0 | `lower.rs:2833` | only where a program reads barycentrics (per-vertex/SV_Barycentrics/pull-model) and draws lines or points; ordinary triangle interpolation is exact (INFERRED reachability) |
| `v_interp_p2_f32` | 5,809 | 0/5,809/0/0 | `lower.rs:2833` | only where a program reads barycentrics (per-vertex/SV_Barycentrics/pull-model) and draws lines or points; ordinary triangle interpolation is exact (INFERRED reachability) |
| `image_sample` | 4,951 | 0/4,840/111/0 | `lower.rs:12339` | non-pixel stages only: reads level 0 (CS population 111 of 4,951; PS derivative sampling exact) |
| `v_cvt_f16_f32` | 3,060 | 22/758/1,277/1,003 | `lower.rs:10434` | host f16 conversion may round toward zero; console rounds to nearest |
| `v_fmaak_f32` | 2,973 | 18/2,111/766/78 | `lower.rs:9227` | fused f32 multiply-add is DXIL FMad: the driver may round once or twice |
| `buffer_load_dwordx3` | 2,908 | 116/808/1,623/361 | `lower.rs:12885` | a CBV read per lane is taken to have a 16-byte stride |
| `v_sin_f32` | 2,836 | 15/1,790/790/241 | `lower.rs:4211` | below 2^-12 turns the host constant differs in the last place |
| `v_interp_p1ll_f16` | 2,631 | 0/2,631/0/0 | `lower.rs:2833` | only where a program reads barycentrics (per-vertex/SV_Barycentrics/pull-model) and draws lines or points; ordinary triangle interpolation is exact (INFERRED reachability) |
| `v_interp_p2_f16` | 2,631 | 0/2,631/0/0 | `lower.rs:2833` | only where a program reads barycentrics (per-vertex/SV_Barycentrics/pull-model) and draws lines or points; ordinary triangle interpolation is exact (INFERRED reachability) |
| `buffer_load_dwordx2` | 2,522 | 52/246/1,111/1,113 | `lower.rs:12885` | a CBV read per lane is taken to have a 16-byte stride |
| `image_store` | 2,406 | 0/768/1,638/0 | `lower.rs:11993` | stores write all four channels of a float format |
| `v_rcp_iflag_f32` | 1,940 | 125/1,043/526/246 | `lower.rs:9429` | hardware reciprocal is approximate (1 ULP); the lowering divides |
| `v_cos_f32` | 1,620 | 13/621/766/220 | `lower.rs:4211` | below 2^-12 turns the host constant differs in the last place |
| `image_sample_d` | 1,268 | 0/1,268/0/0 | `lower.rs:12401` | cube views only: no anisotropic filtering (longer axis decides); non-cube explicit gradients exact |
| `v_fma_mixlo_f16` | 1,025 | 0/81/54/890 | `lower.rs:9541` | FMad in f32 then legacyF32ToF16 to one half (two rounding steps) |
| `tbuffer_load_format_xy` | 616 | 0/0/54/562 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `tbuffer_load_format_xyzw` | 614 | 1/0/80/533 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `buffer_store_format_xyzw` | 587 | 0/16/571/0 | `lower.rs:13122` | typed stores write all four channels of a float format |
| `buffer_load_format_xyz` | 496 | 0/15/217/264 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `v_interp_mov_f32` | 413 | 0/413/0/0 | `lower.rs:2833` | only where a program reads barycentrics (per-vertex/SV_Barycentrics/pull-model) and draws lines or points; ordinary triangle interpolation is exact (INFERRED reachability) |
| `s_sendmsg` | 380 | 0/0/0/380 | `lower.rs:5348` | mesh allocation request not expressed: counts are the declared maxima |
| `v_add_f16` | 361 | 0/80/281/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `buffer_load_format_d16_x` | 223 | 0/0/223/0 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `v_pk_fma_f16` | 202 | 10/58/134/0 | `lower.rs:10725` | a constant/literal operand is refused (no such operand seen; all 202 sites translated) |
| `buffer_load_format_xyzw` | 186 | 1/104/9/72 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `v_mul_f16` | 178 | 0/166/12/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `v_pk_mul_f16` | 174 | 0/46/128/0 | `lower.rs:10788` | packed f16 arithmetic in f32 (mul/min/max special-cased; the rest FMad) |
| `buffer_store_format_d16_xyzw` | 146 | 0/0/146/0 | `lower.rs:13122` | typed stores write all four channels of a float format |
| `v_fmac_f16` | 145 | 4/124/17/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `tbuffer_load_format_xyz` | 123 | 0/0/0/123 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `image_gather4_l_o` | 99 | 0/0/99/0 | `lower.rs:12570` | gather level rounded to a whole one; edge coordinates clamped |
| `v_pk_add_f16` | 96 | 10/16/70/0 | `lower.rs:10788` | packed f16 arithmetic in f32 (mul/min/max special-cased; the rest FMad) |
| `buffer_load_format_xy` | 94 | 3/19/46/26 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `v_fma_mixhi_f16` | 88 | 0/0/6/82 | `lower.rs:9541` | FMad in f32 then legacyF32ToF16 to one half (two rounding steps) |
| `v_fma_f16` | 74 | 0/58/16/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `image_sample_b` | 66 | 0/66/0/0 | `lower.rs:12339` | non-pixel stages only: bias taken as the level (CS population 0; PS exact) |
| `v_sub_f16` | 58 | 4/48/6/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `buffer_load_format_d16_xyzw` | 56 | 0/0/56/0 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `v_rcp_f16` | 35 | 0/14/21/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `image_gather4_l` | 33 | 0/0/33/0 | `lower.rs:12570` | gather level rounded to a whole one; edge coordinates clamped |
| `image_sample_d_cl` | 33 | 0/33/0/0 | `lower.rs:12401` | cube views only: no anisotropic filtering (longer axis decides); non-cube explicit gradients exact |
| `v_rsq_f16` | 28 | 0/28/0/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `v_med3_f16` | 8 | 0/8/0/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `global_load_ushort` | 6 | 0/0/6/0 | `lower.rs:1811` | sub-dword field taken not to cross a dword |
| `v_max_f16` | 5 | 0/0/5/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `v_exp_f16` | 4 | 0/0/4/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `v_pk_max_f16` | 4 | 0/0/4/0 | `lower.rs:10788` | packed f16 arithmetic in f32 (mul/min/max special-cased; the rest FMad) |
| `v_trunc_f16` | 3 | 0/0/3/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `tbuffer_load_format_x` | 2 | 0/0/0/2 | `lower.rs:7723` | descriptor channel swizzle taken as identity; elements of 4 B+ dword-aligned |
| `v_pk_min_f16` | 2 | 0/0/2/0 | `lower.rs:10788` | packed f16 arithmetic in f32 (mul/min/max special-cased; the rest FMad) |
| `v_min_f16` | 1 | 0/0/1/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |
| `v_sqrt_f16` | 1 | 0/0/1/0 | `lower.rs:10477` | f16 arithmetic runs in f32 and rounds twice |

Reachability: the count is *all* uses of the opcode; the divergence applies only under the condition
in the last column (some conditions are INFERRED because the container does not carry the runtime
fact - descriptor kind, sampler state, view format, primitive topology). A program can use a listed
opcode and never hit the divergence path.

### 4.4 Program-level approximations (not per opcode)

These are larger in population than any single opcode class and must be read together with §4.5:

- **Wave64 -> half-wave form ("local waves")**: 1,532 of 2,010 programs (76.2%) are wave64, carrying
  1,735,987 instructions (46.8%): CS 419 programs/594,154 instructions, PS 541/833,677, MS 380/276,024,
  VS 192/32,132. A wave64 program on the 32-lane host is exact when its cross-lane needs fit 32 lanes;
  else it is folded exactly **only in compute** (the fold path is entered for
  `native.stage == HwStage::Cs`, `emit/mod.rs:788`); otherwise each 32-lane half acts as a wave of
  its own (APPROXIMATE, `lower.rs:714`, `docs/wave64-folded.md:14-34`); else refused. In this
  corpus the saved run recorded 0 refusals, so every program took one of the first three forms. The
  corpus cannot say how many were folded (the log was not run with `VICTORY_WAVE_WHY`).
- **Loop caps**: every loop is cut at 128 iterations in a pixel shader, 256 in vertex/mesh, 4,096 in
  compute (`lower.rs:13862-13876`; the cap is a measured hang mitigation, 2026-11-24). Genuine
  longer loops are truncated (shortcut audit #2).
- **Join values**: without `VICTORY_STRICT_JOINS` a value without a DXIL form entering a join becomes
  zero instead of refusing; 40 title programs translate that way (`lower.rs:13937`).
- **First-half pairs**: 9 programs translate only through the retry that evaluates first-half
  interpolations as pairs (`emit/mod.rs:561-580`).
- **LDS bounds and meetings, atomics ordering, waterfall loops**: addressed by their own machinery
  (`lower.rs:5979`, `emit/lds.rs`, `resource.rs`); not enumerable per opcode and outside this
  census's scope.

### 4.5 Ranked correctness risks

Ranked by population x correctness impact x evidence strength. "Population" is instructions (and
programs) in this corpus; "conditional" means reachable only in a subset the container does not
identify.

1. **R1 - the float MODE register is not modelled** (`s_setreg_imm32_b32`, 670 MODE sites in 493
   programs, 24.5%): the console's denorm/round behaviour can differ from the host's default for every
   float op after the mode change; the divergence is unbounded by this census (UNKNOWN field
   semantics) and could exceed one ULP. Evidence: §4.1. **Falsify/confirm**: resolve the field
   semantics from the public ISA description, then run one same-stage capture with an env-gated
   translation log of (program, field, value) and compare the 218 programs that set value 3 against
   the reference picture with the console mode emulated (not implemented) or at least record the
   divergence class.
2. **R2 - wave64 programs lowered as half-waves** (1,735,987 instructions / 1,532 programs, 46.8%):
   a whole-console-wave result becomes a half-wave result wherever the exact and folded forms fail; PS
   541, MS 380 and VS 192 programs have no folded form today. Evidence: `emit/mod.rs:788-830`,
   `lower.rs:714`, `docs/wave64-folded.md`. **Next**: a `VICTORY_WAVE_WHY=1` run counting
   `WAVE64-RETRY local waves` per stage; that number is the real approximation population, and an
   image A/B with `VICTORY_WAVE_LOCAL=idiom` bounds it.
3. **R3 - `s_waitcnt` dropped** (188,343 instructions, 1,956 programs): memory-visibility edges the
   console's waits enforce are reconstructed from the layer's barrier/fence model; a program that
   relies on a wait without a barrier/LDS edge would race on the host. No in-game corruption has been
   attributed to it (INFERRED). **Next**: translate a synthetic program whose only ordering edge is
   `s_waitcnt` and inspect the emitted DXIL for a fence; extend the LDS/atomic tests with that shape.
4. **R4 - fused f32 multiply-add via DXIL FMad** (590,248 instructions, 15.9%): `v_fmac_f32` 329,833,
   `v_fma_f32` 226,219, `v_fma_mix_f32` 30,110, `v_fmaak_f32` 2,973 plus 1,113 mix halves.
   DXIL FMad may or may not be contracted by the driver; if not, the result differs in the last place.
   NVIDIA's compiler generally fuses (INFERRED, not measured here). Evidence: `lower.rs:9227`.
   **Next**: pin the lowering (it is), and if a numeric-parity testbed exists, compare a fused and an
   unfused form of one of the lighting computes.
5. **R5 - reciprocal family** (51,972: `v_rcp_f32` 50,032 + `v_rcp_iflag_f32` 1,940): the hardware
   reciprocal is approximate (1 ULP per the marker) and `v_rcp_iflag_f32` carries the
   input-flag behaviour of the reciprocal form, which the layer does not model either; the lowering
   divides exactly. The relative difference can exceed the hardware's by construction. Evidence: `lower.rs:9429`. **Next**: a sample-vector comparison documenting the
   accepted divergence, or an approximate-reciprocal DXIL form if parity demands it.
6. **R6 - first-lane reads** (17,392; 6,735 in wave64 programs): where not every lane runs, the
   translation refuses; `VICTORY_FIRSTLANE_OWN=1` instead takes the host half-wave's first lane
   (approximate for a differing value). Default refuses, so the risk is opt-in. Evidence:
   `lower.rs:9908`. **Next**: image A/B with the switch on, plus a test pinning the "refuse unless
   flag" contract.
7. **R7 - typed buffer loads and CBV reads** (37,279 in 16 opcodes): descriptor channel swizzle taken
   as identity (`buffer_load_format_*` 10,913, `tbuffer_load_format_*` 1,355), a CBV read per lane
   taken to have a 16-byte stride (`buffer_load_dword*` 19,069), typed stores taken to write four
   channels (`buffer_store_format_*` 733). Evidence: `lower.rs:7723`, `12885`, `13122`.
   **Next**: the two-row CBV test (shortcut audit shortlist #10) and a swizzled-descriptor vector.
8. **R8 - image access** (8,856): non-pixel `image_sample` reads level 0 (CS 111 instructions in 20
   programs; the 730-program validator class behind the marker), gather level rounding
   (`image_gather4_l` 33 + `image_gather4_l_o` 99, CS only), cube-gradient samples without
   anisotropic filtering (`image_sample_d` 1,268 + `image_sample_d_cl` 33, PS, cube views only),
   and `image_store` writing four channels (2,406; CS 1,638 / PS 768). Evidence:
   `lower.rs:12339`, `12570`, `12401`, `11993`. **Next**: §7 items 6 and 7.
9. **R9 - interpolation and barycentrics** (17,293 incl. the f16 halves): ordinary triangle
   interpolation lowers through the declared mode; the open risk is programs that read barycentrics
   (per-vertex inputs / SV_Barycentrics / pull-model) on line or point primitives, where the console's
   i/j are not checked. Evidence: `lower.rs:2833` (INFERRED reachability). **Next**: a line/point
   draw test with one such program, or refuse the combination.
10. **R10 - f16 arithmetic and result rounding** (9,701): results are computed in f32 and converted;
   the host conversion may round toward zero where the console rounds to nearest (the
   `VICTORY_F16_NEAREST=1` switch pays a dozen instructions per result for exact rounding), and
   fused f16 multiply-adds round twice. Evidence: `lower.rs:10434`, `10477`, `10788`,
   `10725`. **Next**: A/B the nearest switch on one f16-heavy scene.
11. **R11 - export semantics** (`exp`, 6,179): position exports 1/2 are taken as clip then cull
    distances in semantic order without the misc vector (point size, render-target/viewport index);
    programs exporting those are refused rather than wrong. Evidence: `lower.rs:13403`.
12. **R12 - sin/cos constant** (4,456: `v_sin_f32` 2,836 + `v_cos_f32` 1,620): below 2^-12 turns
    the host constant differs in the last place; negligible. Evidence: `lower.rs:4211`.
13. **R13 - mesh output counts** (380 programs): `s_sendmsg` is a no-op and each lane culls its
    primitive against the declared maxima instead of using the program's allocation request; the one
    over-32-KiB mesh container of the corpus is the group-(a) defect already recorded (shortcut audit
    §4). Evidence: `lower.rs:5348`, `5373`, `docs/research/gdkx-residual-decisions.md` §3.
14. **R14 - bounded tail**: `s_swappc_b64` 41 (vertex fetch; designed around, results as inputs),
    `v_pk_fma_f16` 202 (only a constant operand would refuse; none did), `global_load_ushort` 6
    (sub-dword field taken not to cross a dword), v_pk_* constant operands (none seen),
    `v_mbmcnt`-style ballot ops (part of R2's machinery, not a separate divergence).
15. **R15 - program-level refusals whose class cannot be decomposed**: 0 in this corpus. The recorded
    full-title 22-class "no wave32 lowering" failures are outside this corpus (audit §6 caveat) and the
    census cannot split that class either (no translator runs were made).

**Classes that are NOT approximated**: the 286 T opcodes carry no `shortcut:` marker reachable from
them; that is not a proof of bit-exactness (the whole-translation model has its own known gaps, e.g.
the wave-level form and the LDS/atomic ordering machinery), only that no documented divergence is
attached to the instruction.

## 5. Cross-checks against the saved run

| check | result | source |
|---|---|---|
| containers / programs | 2,010 / 2,010, one native program each | `shaders-r2-census.txt`, reproduced this round |
| per-stage programs | CS 653, MS 380, PS 785, VS 192 | same |
| wave32 marker | CS 234, PS 244, VS 0, MS 0 | `docs/research/title-shader-census.md` section 3, identical |
| corpus files linked to saved log | 2,010 of 2,010 (1,970 exact (stage,hash) + 40 `-mask` twins) | `run-shadersave-r2.err.log`, this round's `crosscheck3.py` |
| "shader translated" / "does not translate" | 2,010 / 0 | same log |
| decode errors / unknown opcodes / unknown encodings | 0 / 0 / 0 | this round's decoder |
| instruction bytes covered | 20,343,720 of 20,704,000 = 98.26% | this round; the rest is the code-region constant table |

What this cross-check does **not** show: that the translator's output for any individual opcode is
bit-exact. It shows the corpus is the exact population the saved run translated, and that the
decoder's view of that population is self-consistent. The per-opcode support column is static
(§2) and was not produced by running the translator.

## 6. Vectors and tests the lead should add

The point of these is to turn this one-off census into a regression guard without committing any game
bytes. The existing harnesses to extend: `crates/victory-shader/src/emit/census_tests.rs` (the
per-opcode translate-or-refuse census), the synthetic container builders in `native.rs` tests
(`fssm`/`title_like_part`/`title_like_fssm`/`xbch`), and the exact-code assertions used by
the `emit/mod.rs` tests.

- **T1 (highest value) - env-gated corpus instruction census.** A test that reads
  `VICTORY_CONTAINER_DIR` (skip cleanly when unset, bare-CI safe; precedent: the G5c corpus-test
  plan): iterate `*.cdxil`, run the crate's own `native_programs` + `gfx10::decode`, aggregate
  (stage, name) counts, and assert: one program per container; stage population
  CS 653 / MS 380 / PS 785 / VS 192; total 3,710,418 instructions; 372 distinct opcodes; 0 unknown
  opcodes/encodings; the wave32 marker counts. Pin the top opcodes by name and count
  (`v_mul_legacy_f32` 537,540; `v_fmac_f32` 329,833; `v_fma_f32` 226,219; ...). This is the
  only test that exercises the real title ISA; it costs no game data in the repository.
- **T2 - opcode-support pin.** Extend `census_tests.rs::every_opcode_translate_or_refuse_never_panic`:
  keep the per-opcode sweep, then assert the *class inventory*: the refused-by-name set is exactly
  `s_setreg_imm32_b32`, `s_swappc_b64` (`lower.rs:6623-6630`); the DROPPED names translate
  (`ir.rs:1479-1499`); no panic. This makes the audit's "the refusal reasons collapse into classes"
  a pinned fact.
- **T3 - wave-size/decoder matrix.** Using the `native.rs` FSSM builders: one program each for
  flag-word bit 5 set/clear across CS/PS/VS/MS; assert `NativeProgram::wave64` and that the decoder
  follows the branch shapes of each. (The corpus proved the read; the test keeps it.)
- **T4 - non-pixel sample level pin.** A synthetic CS program with `image_sample` through
  `emit::translate`: assert it translates and the emitted DXIL uses the level-0 sample path
  (`lower.rs:12343-12347`). A pixel-shader twin must use the derivative path. The existing
  `emit` tests already assert exact emitted words for instruction shapes.
- **T5 - first-lane contract.** In `emit/wave64_tests.rs`: where not every lane runs, the translation
  refuses without `VICTORY_FIRSTLANE_OWN` and takes the own-half first lane with it; pin both.
- **T6 - f16 nearest switch.** With `VICTORY_F16_NEAREST=1` a half-writing op emits the exact-rounding
  sequence, without it the plain conversion (`lower.rs:10434-10437`); assert the two differ and both
  translate.
- **T7 - MODE/dropped contract.** A synthetic program with `s_setreg_imm32_b32` and an
  `s_waitcnt`: assert it translates (Missing values, no side effect), and a variant whose
  setreg result feeds an export/branch refuses (the documented refusal semantics,
  `lower.rs:6488-6497`).
- **T8 - out-of-tree re-run after decoder changes.** Keep `instr-census` scripts; after any
  `gfx10` change, rerun and diff `opcodes.csv`. This is a method, not an in-repo test.

## 7. Next actions (ranked)

1. **MODE semantics (R1).** From the public ISA description for the hardware register id 1 field at
   offset 2 size 2 (the repository names the register, `gfx10/sp3.rs:389-403`, but not the field),
   determine what value 3 means; then decide between emulating the mode (denormal flush on every
   affected float op - costly, must be measured) and recording an accepted divergence. The census
   already gives the exact work list: the 493 programs / 670 sites.
2. **Land T1** (corpus census test) - cheap, high value, and the only guard against decoder drift on
   the title's real ISA.
3. **Measure R2** with one `VICTORY_WAVE_WHY=1` same-stage run: count `WAVE64-RETRY local waves`
   by stage. If PS/MS/VS programs are a large share, decide whether to extend the folded form beyond
   compute (`emit/mod.rs:788`) or to make `VICTORY_WAVE_LOCAL=idiom` the default (refuses the
   approximate class rather than drawing it).
4. **A/B `VICTORY_FIRSTLANE_OWN`** (R6) on one scene: image diff + `failure_lines` + any log
   difference.
5. **A/B `VICTORY_F16_NEAREST`** (R10) on one f16-heavy scene: image diff + frame cost.
6. **CS implicit-derivative samples (R8)**: identify the 20 CS programs that use `image_sample` and
   check the G-buffer resolve / sky passes visually against the console-like level; if wrong,
   implement derivative estimation from neighbouring lanes (the marker names the fix).
7. **CBV stride and typed-buffer swizzle vectors (R7)**: the two-row CBV test (shortcut audit #10) and
   a swizzled-descriptor vector (audit #8).
8. **Re-census** on the next saved container set (a later scene, and the 25,985-container full title
   save if one exists) and diff `opcodes.csv`; the method is corpus-independent.

## 8. Reproduction

All commands read-only on the repository and the corpus; write only under
`C:\work\gdkx-tools\instr-census\out\`:

```
C:\Users\PC\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe C:\work\gdkx-tools\instr-census\gfx10_census.py
C:\Users\PC\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe C:\work\gdkx-tools\instr-census\census2.py
C:\Users\PC\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe C:\work\gdkx-tools\instr-census\classify_final.py
C:\Users\PC\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe C:\work\gdkx-tools\instr-census\stats.py
C:\Users\PC\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe C:\work\gdkx-tools\instr-census\setreg.py
C:\Users\PC\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe C:\work\gdkx-tools\instr-census\crosscheck3.py
```

The scripts take their paths as constants (corpus `C:\work\victory-test\shaders-r2`, repository
`C:\work\victory\crates\victory-shader\src`, output `out\`); the opcode name table is parsed
from `gfx10/opcodes.rs` at run time. Outputs: `census.json` (per-stage opcode counts),
`census2.json` (per-wave counts, container hashes), `opcodes.csv` (the full per-opcode table used
by §3.2), `evidence.json`/`coverage.json` (source-name sites), `arms.json` (the dispatch-arm
scan), plus the table fragments. The scripts are ~1,000 lines of Python and run over all 2,010
containers in a few minutes.

## 9. NDA / GPL-3.0 boundary

This record contains only independently derived facts: counts, per-opcode totals, repository
`file:line` citations, and the repository's own opcode names (already in the repository, from the
MIT-licensed Mesa table `gfx10/opcodes.rs`). It contains no container bytes, no native ISA text or
`-dumpbin` output, no header text, no NDA document text and no GDK binary content. The saved corpus
was read only; no write on `C:\work\victory-test` or `E:\`. Nothing here requires the E:
documents: the census is derived from the repository and the saved artefacts alone.

## 10. What this does not establish

- **No per-opcode bit-exactness**: the support status is static from the translation source; the
  census proves presence, decode and the population, not that the emitted DXIL computes what the
  console computes. That would need either a DXIL bitcode parser over the saved `.dxil` or a GPU
  comparison harness.
- **No reachability proof for the conditional approximations**: whether a given descriptor is a CBV,
  a sampler anisotropic, a view swizzled, or a primitive a line is runtime data the containers do not
  carry; those rows are INFERRED.
- **No decomposition of the "22 no wave32 lowering" refusal class** (audit §6 caveat): no translator
  run was made, so the census cannot say which corpus programs would be refused by a stricter wave
  setting.
- **The corpus is the early-game sample** (CS/MS/PS/VS only; no GS/HS/DS containers), so the opcode
  universe is that sample's, not the whole title's.
- **The dropped-wait substitution is not verified**: the census counts `s_waitcnt` but cannot see the
  ordering edges it would enforce.

## 11. Addendum (round 192, 2026-12-02): the MODE field mapping is settled

The census's R1 finding (`HW_REG_MODE` writes decoded as a 2-bit field at offset 2 with values 0 and 3)
now has a public-ISA mapping, recorded in design 196: the AMD RDNA/CDNA ISA puts the MODE register's
**FP_ROUND in bits 3:0 - [1:0] the single-precision round mode, [3:2] the double/half-precision round
mode - with 0 = nearest even, 1 = +infinity, 2 = -infinity, 3 = toward zero**. The title's writes are
therefore **FP_ROUND[3:2] = toward zero for double/half precision** (0 restores nearest-even), never the
single-precision bits; the affected class is f16 arithmetic inside those scopes, not all float math.
The census's R1 row and R1 risk rank should be read with that refinement; the opcode counts and the
program population are unchanged. See docs/pc-native-memory.md section 195-196 for the decision and the
named future fix (statically-scoped toward-zero conversion at the f16 conversion points).

**Correction (round 201, task-44): the MODE/f16 round-mode fix named as a future fix is already implemented, partially, in HEAD source.** `crates/victory-shader/src/emit/lower/round16.rs` tracks MODE.FP_ROUND[3:2] statically and `emit/lower.rs` applies Explicit(0) as nearest-even and Explicit(3) as toward-zero at the scalar f16 conversion sites (default-on, no switch; it existed in the design-196 commit `ff19e58`). Coverage is partial (packed/fma-mix/interpolation/d16/wave-sum sites are not tracked) and tests exist but are narrow; design section 205 records the corrected status and the gap list.
