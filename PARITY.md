# Parity with PascalVODKA 0.9.17

Release 0.9.18 moved to another engine base (BudgetVice). This page lists what 0.9.17 had and where it is now, so that nothing stays lost by accident. Work still to do is in [CARRY.md](CARRY.md).

Compared from source on 31 December 2026: the 0.9.17 release tree against `main` at `fb18933`. **"In the engine" means that the code reads the switch. It does not mean that the feature was tested again on this base.**

An engine switch without a launcher row still works as a line in `PascalVice.ini` (`PascalVODKA.ini` in 0.9.22) beside the launcher, for example `LARP_VSYNC = 1`.

## Lost with the move

| 0.9.17 | Now |
| --- | --- |
| Even waits in translated shaders (`LARP_EVEN_WAITS`, on by default) | Missing. Carry item 1. |
| Lamp shadow memory order (`LARP_LAMP_SHADOW_FENCE`, on by default) | Missing. Carry item 1. |
| Keys F7, F8 and F9 left to mods (`LARP_RESERVE_F7`, `_F8`, `_F9`); FasterMP uses F8 and F9 | Back as `LARP_RESERVE_F7`, `LARP_RESERVE_F8`, `LARP_RESERVE_F9` (off by default) in [#37](https://github.com/CheatoOfficial/PascalVice/pull/37). Carry item 5. |
| Performance panel without the memory list (`LARP_PERF_OVERLAY_COMPACT`) | Back as `LARP_PERF_OVERLAY_COMPACT=1` (off by default) in [#38](https://github.com/CheatoOfficial/PascalVice/pull/38). |
| Settings changed from a file while the game runs (`LARP_SETTINGS_LIVE`) | Replaced by `set.` lines in the live switches file (`LARP_LIVE_SWITCHES`). |
| Skip the images for CPUs without AVX2 (`LARP_NO_IVB`) | Replaced by `LARP_IVB`. |
| Translator for CPUs without AVX2 (`tools/ivb`) | Lost in 0.9.18 and 0.9.19, back since 0.9.20. |

## In the engine, no launcher row

The 0.9.17 launcher could set these; the current one can't.

| Area | Switches |
| --- | --- |
| Display | `LARP_VSYNC`, `LARP_NO_TEARING`, `LARP_ULTRAWIDE` |
| Upscaling and frame generation | `LARP_DLSS_PRESET`, `LARP_DLSS_INT8`, `LARP_XESS_FG` |
| Ray tracing and lighting | `LARP_RT`, `LARP_RT_FAST_TRACE`, `LARP_LIGHTING_SPLIT` |
| Overlay | `LARP_PERF_OVERLAY`, `LARP_OVERLAY_THEME`, `LARP_HIDE_PIPELINE_BANNER` |
| Controller | `LARP_DS_HAPTICS`, `LARP_DS_LIGHTBAR`, `LARP_DS_TRIGGERS` |
| Mods and language | `LARP_NO_MODS`, `LARP_MODS_DIR`, `LARP_GAME_LANGUAGE` |
| Tuning | `LARP_ASYNC_COMPUTE`, `LARP_SUBRENDER_WORKERS`, `LARP_SHADER_OPT`, `LARP_KEPT_MIPS_MB`, `LARP_DSTORAGE_CACHE_GB` |

## Locked rows in F10

A switch the launcher passes wins over the F10 menu, so its row can't be changed in the game. This is by design for a line you write yourself, but not wanted for the launcher's own defaults ([#1](https://github.com/CheatoOfficial/PascalVice/issues/1)). Carry item 2.

## Checks before the next release

Tick one only with a run that shows it: build, card, scene, and the log or a recording.

- [ ] Upscaler, render scale and frame generation can be changed in F10 after a start from the launcher.
- [ ] VSync can be turned on without editing a file.
- [ ] A `.dll` or `.asi` mod in `mods` loads, and `LARP_NO_MODS=1` stops it.
- [ ] Ultrawide: the HUD and menus fit at 3440x1440.
- [x] A CPU without AVX2 reaches the world. ([#34](https://github.com/CheatoOfficial/PascalVice/issues/34): i5-2500K with a GTX 1050 Ti on 0.9.22 `engine\vodka-v2.exe`; the log shows the translated `victory-ivb` images loaded, 54 minutes, normal exit, no device removal.)
- [x] A save from 0.9.17 loads. (EVGA GTX 1060 6GB, driver 582.78, on 0.9.22 `engine\vodka.exe` at 1280x720 FSR 0.33; 11-slot pre-0.9.18 save profile loaded cleanly into exterior daylight gameplay, 5h 04m 42s across 3,459 5s windows, 22.7 median / 22.6 avg / 27.6 max fps, 0 dropped indirect executions, `no_room=0`, `level=0`, 0 panics, ended on `0x887A0006` at 5h04m.)
- [ ] Night: cars near street lamps are neither white nor black.
- [ ] Day, indoors (motel room 06): no glowing specks, and the phone is readable. Both faults are known in 0.9.22.
- [x] The package holds every licence text that THIRD-PARTY-NOTICES.txt lists. (Verified against `PascalVice-0.9.24.zip` release package: all 21/21 `Package` paths in `THIRD-PARTY-NOTICES.txt` — `LICENSE`, `engine\licenses\*`, `engine\meshemu\tools\*`, `engine\fsr\LICENSE.md`, `engine\xess\LICENSE.txt`, and `tools\ivb\python\*` — are present with 0 missing.)
