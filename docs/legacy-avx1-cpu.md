# CPUs without AVX2

For Intel processors before Haswell, such as an i5-2500K, i7-3770 or Xeon E5-2690 v2, and down to Core 2
(Penryn, 2008) with SSE4.1.

The game was compiled for the console's processor, so its own code uses AVX2, FMA, BMI and F16C. An engine built for older
processors (`engine\vodka-v2.exe` for x86-64-v2, `engine\vodka-v1.exe` for x86-64 baseline, which the launcher picks by
itself) is not enough: the game's files must be translated too, once per game build.

<p align="center">
  <img src="art/cpu-fallback.svg" alt="CPU fallback matrix: AVX2 uses the main engine, AVX1 uses vodka-v2 with victory-ivb images, Core 2 Penryn SSE4.1 uses vodka-v1 with victory-core2 images in testing, and CPUs older than SSE4.1 are research only." width="1180">
</p>

## What to do

Nothing: press Play. `PascalVice.exe` (named `PascalVODKA.exe` in 0.9.22) sees the processor, starts the matching engine,
and translates the game's files before the shaders are prepared. That took 14 seconds on a 16-core PC for the AVX1
images (60 seconds for the Core 2 images) and takes longer on an older one. It is done again only when the game's own
files change. The translator runs in its own copy of Python (`tools\ivb\python`), so nothing has to be installed. It
writes `victory-ivb-*.dll` (AVX + SSE4.2 CPUs, Sandy Bridge and up) or `victory-core2-*.dll` (SSE4.1 CPUs, Core 2
Penryn and up) into `cache\images` and does not change the game's files.

If it does not work, `logs\translate.log` says why. By hand, or for another PC: `tools\ivb\make-ivb-images.cmd
"C:\path\to\game" "C:\path\to\output"` (AVX1 for Sandy Bridge and up, or add a third argument `core2` for SSE4.1), then
copy the `victory-ivb-*.dll` or `victory-core2-*.dll` files into `cache\images`.

Published releases support AVX1 (Sandy Bridge / Bulldozer) and newer. Core 2 Penryn (SSE4.1) support is in testing in draft PR #41; processors older than SSE4.1 are not supported yet. The AVX1 images need AVX, SSE4.2, POPCNT and AES-NI; the Core 2 images need SSE4.1, SSSE3, SSE3 and SSE2.

## Older than Core 2 Penryn (pre-SSE4.1)

Draft PR #41 adds a baseline `x86-64` engine (`vodka-v1.exe`) and a `--target core2` translation to SSE4.1/SSSE3/SSE2 title images; instruction tests and a Bochs CPU-model smoke test pass, while the in-game run is pending. Processors older than Core 2 Penryn (Merom/Conroe/Kentsfield with SSSE3 but no SSE4.1, AMD K10 with SSE4a but no SSSE3, Athlon 64 with SSE2/SSE3) are research only. They would need a second lowering target that emits only SSE2/SSE3, plus a matching CPUID gate in the launcher and loader. The baseline v1 engine already exists, so the work is mostly in the translator and test matrix; these CPUs are far below the game's practical CPU needs, so expect very low frame rates.

## How it works

- `aot_patch_pe.py` finds every instruction such a processor lacks. For `--target ivb`, `ivb_lower.py` replaces
  AVX2/FMA/BMI/F16C with SSE4.2 and AVX code. For `--target core2`, `vex_to_sse.py` lowers every VEX instruction
  (128- and 256-bit, including AVX2/FMA forms) to SSE4.1/SSSE3/SSE2, emulates the upper 128 bits of YMM registers in
  per-thread TLS slots, and lowers AES-NI, PCLMULQDQ, SSE4.2 PCMP string instructions and POPCNT with helper routines.
  Longer replacements go into a new `.ivb` section.
- The loader takes the translated files only on a processor that lacks the instructions. `LARP_IVB=1` takes them on any
  processor, to test them, `LARP_IVB=0` never does, and `LARP_IVB_DIR` names another folder for them.
- The AVX1 translated code keeps scratch values in TLS slots 32 to 47. The Core 2 translated code keeps the upper halves
  of YMM0..15 in TLS slots 0 to 31 and temporaries in slots 48 to 63. The engine reserves all 64 slots when it starts.

## What was tested

With 0.9.20 the owner of an i7-3770 (Ivy Bridge) reported that the game starts and plays.

In PascalVODKA 0.9.9 the translated files reached the menu and the world on a Xeon E5-2690 v2 (Ivy Bridge). On Sandy
Bridge they have only been tested by comparing results on a newer processor.

The Core 2 target's instruction translations were compared against real hardware in native tests (all 568 non-Core 2
instruction forms in the title images, plus randomized AES/PCLMUL and SSE4.2 string-compare cases), and the translated
Core 2 images for all six title files are produced by `tools\ivb\make-ivb-images.cmd ... core2` and load with Windows'
loader. A small UEFI smoke test was also run under Bochs CPU models: on the emulated Core 2 Penryn T9600, 15 lowered
sequences (including SSE4.1, SSSE3, YMM upper-half TLS emulation, FMA and vzeroupper) executed with correct results; the
same CPU-feature selection checks chose `vodka-v1.exe` + `victory-core2-*` there, `vodka-v2.exe` + Core 2 images on
SSE4.2-without-AVX models, ivy-bridge images on Sandy/Ivy Bridge, the v3 engine on Haswell/Ryzen, and refused
pre-SSE4.1 models (Phenom 8650, Athlon 64).

## Credit

Based on the prototype `qwowoodkdjdjrrbfj` shared in
[skuza-oss/vodka#815](https://github.com/skuza-oss/vodka/issues/815) (GPL-3.0-or-later).
