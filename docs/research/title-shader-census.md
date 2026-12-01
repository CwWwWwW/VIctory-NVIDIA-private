# The title's own shader containers: census, and the FSSM wave-size flag settled

Status: round 66 (2026-12-01), branch `feat/pc-native-memory`. Area: instruction/format understanding
(FSSM record metadata) and translation verification with real title containers. The worklist entry is
round 66; the session summary is in the handoff ("Round 95"). This note answers the open question left
by worklist round 65 ("[WaveSize(32)] compute keeps the FSSM FLAG_WAVE32 bit clear while the DXIL PSV
says 32, so a real title container is needed before changing the translator's wave64 read").

## 1. How the containers were obtained

`crates/victory-gpu/src/pipeline.rs:176-186`: with `VICTORY_SHADER_SAVE=<dir>`, every shader the title
hands the layer is written as `<hash>.<stage>.cdxil` exactly as the title gave it, and its translated
PC DXIL as `<hash>.<stage>.dxil`. One same-stage run through `C:\work\victory-test\run-arm.ps1`
(90 s of gameplay after the world was reached, `-ExtraSet @('VICTORY_SHADER_SAVE=C:\work\victory-test\shaders-r2')`,
log `C:\work\run-r244.log`, 2026-12-01 13:56-14:00) produced **2010 containers**, each with a translated
`.dxil` and **0 "shader does not translate"** lines in the error log. Run summary: world_reached=True,
failure_lines=0, no device removals, no leftover processes.

The census scripts are outside the repository (no game data is committed):
`C:\work\victory-test\analyze-shaders2.py` (census) and `analyze-shaders.py` / `pick-examples.py`
(per-record views). The dump directory is `C:\work\victory-test\shaders-r2\`; the census output is
`C:\work\victory-test\shaders-r2-census.txt`.

## 2. Census of the 2010 containers (EXPERIMENTALLY-VERIFIED)

| fact | value |
|---|---|
| programs by stage | CS 653, MS 380, PS 785, VS 192 (one native program per container) |
| native blobs per container | exactly 1 for all 2010 |
| FSSM version | `0x101` for all 2010 |
| stage records per container | exactly 1 for all 2010 (the compiled stage) |
| stages seen | CS, PS, VS, MS only - no GS/HS/DS/LS/ES in this early-game sample |
| XDAT entry kinds | exactly `{0x07, 0x0d, 0x12}` in all 2010 containers |
| containers translated | 2010 of 2010 (0 failures in the run log) |

The fresh official `dxc.exe` containers of worklist rounds 58/65 carry five kinds
(`0x07, 0x0a, 0x12, 0x0d, 0x10`); the shipped title containers carry only three. So the title's build
strips `xbop` and the hash blob, and the "kind `0x0c`/`0x0e` seen" notes in `native.rs` are not
represented in this title sample. `0x12` is present in both. The translator reads only kinds
`0x0c`/`0x0d`, so the difference does not change behaviour; it matters to the corpus factory (a
synthetic corpus does not reproduce a shipped container bit for bit).

## 3. The FSSM record flag bit 5 is the wave32 marker (settled)

`crates/victory-shader/src/native.rs:98-99,856` calls bit 5 of the FSSM record's flags word
(`record+0x14`) `FLAG_WAVE32`: set means the native program runs in 32-lane waves, clear means 64.
Census by stage:

| stage | records | bit 5 set (wave32) | distinct flag words |
|---|---|---|---|
| CS | 653 | **234 (35.8%)** | 14 |
| PS | 785 | **244 (31.1%)** | 14 |
| VS | 192 | 0 | 16 |
| MS | 380 | 0 | 5 |

So the flag is not a rare corner: about a third of the title's compute and pixel programs are wave32.
Cross-check against the official compiler's own dump of the same real containers
(`C:\work\gdkx-tools\scarlett\dxc.exe -dumpbin <container>`): for every example checked, bit 5 set
goes with `enable_wave32: 1` and `WaveSize=32` in the native program, bit 5 clear with
`enable_wave32: 0` and `WaveSize=64`:

- `006d583a371f22ec.compute.cdxil` (flags 0xa0020) -> `enable_wave32: 1`, `WaveSize=32`;
- `00167d58cc5a78d7.compute.cdxil` (flags 0x70000) -> `enable_wave32: 0`, `WaveSize=64`;
- `017e20bf5d2a2258.pixel.cdxil` (flags 0xf0020) -> `enable_wave32: 1`;
- `00ae3e9b98a0ae26.pixel.cdxil` (flags 0xa0000) -> `enable_wave32: 0`.

Therefore `native.rs`'s documented flag is **confirmed on real title data**; no code change is needed,
and none was made. The translator read the bit correctly for all 2010 containers (all translated,
world reached, failure_lines=0). The other bits of the flags word (14-16 distinct words per stage) are
still undecoded; only bit 5 is consumed today.

## 4. Why the synthetic corpus could not reproduce it (UNKNOWN / toolchain quirk)

The round-65 finding stands: a synthetic compute shader compiled with `[WaveSize(32)]` and this
invocation of the official compiler gets DXIL PSV `WaveSize=32` but a **native** program that
`-dumpbin` reports as `enable_wave32: 0`, `WaveSize=64`, and FSSM flags bit 5 clear - so the
precompile in this invocation ignores the attribute for native code generation while keeping it in
the DXIL. That is a toolchain/corpus anomaly, not a format or translator issue. UNKNOWN why (a build
flag may select it; the title's own build clearly produces wave32 natives). Consequence for the corpus
factory: wave32 coverage must come from real title containers (as here), not from `[WaveSize(32)]`
synthetic ones, until the compiler invocation that honours it is found.

## 5. Consequences and next

- The translator's `wave64` input is now backed by real-data evidence for both CS and PS; the fold path
  (`crates/victory-shader/src/fold.rs`) and the IR's lane model apply to the right side of the split.
- New calibration targets from this census: the other 14-16 flag-word bits per stage (UNKNOWN
  meaning; candidates for the same dumpbin/oracle method), and whether the title's remaining scenes
  produce GS/HS/DS containers (not present in the early-game sample).
- The census method is reusable for every later container question: one run with
  `VICTORY_SHADER_SAVE`, then an out-of-repository script; no game bytes are committed.
