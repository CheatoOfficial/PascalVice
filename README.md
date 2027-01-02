<div align="center">

<a href="https://github.com/CheatoOfficial/PascalVice/releases/latest">
  <img src="docs/art/showcase-hero.svg" alt="PascalVice — the PascalVODKA continuation. An unofficial Windows compatibility layer for your own copy of the supported Xbox Series title." width="1200">
</a>

<br>

[![Latest release](https://img.shields.io/github/v/release/CheatoOfficial/PascalVice?style=for-the-badge&label=RELEASE&color=8b7bff&cacheSeconds=300)](https://github.com/CheatoOfficial/PascalVice/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/CheatoOfficial/PascalVice/total?style=for-the-badge&label=DOWNLOADS&color=ff6f9c)](https://github.com/CheatoOfficial/PascalVice/releases)
[![Stars](https://img.shields.io/github/stars/CheatoOfficial/PascalVice?style=for-the-badge&label=STARS&color=70dfed)](https://github.com/CheatoOfficial/PascalVice/stargazers)
[![Issues](https://img.shields.io/github/issues/CheatoOfficial/PascalVice?style=for-the-badge&label=ISSUES&color=ffcf8a)](https://github.com/CheatoOfficial/PascalVice/issues)
[![License](https://img.shields.io/badge/LICENSE-GPL--3.0--or--later-c9beff?style=for-the-badge)](LICENSE)
[![Platform](https://img.shields.io/badge/PLATFORM-WINDOWS%2010%20%7C%2011-70dfed?style=for-the-badge&logo=windows11&logoColor=0b0c1a)](#download-and-play)

<br>

<p align="center">
  <a href="https://github.com/CheatoOfficial/PascalVice/releases/latest"><img src="docs/art/btn-download.svg" alt="Download PascalVice 0.9.27" width="204"></a>
  &nbsp;
  <a href="docs/support.md"><img src="docs/art/btn-guide.svg" alt="Player guide: setup, support, FAQ" width="204"></a>
  &nbsp;
  <a href="https://github.com/CheatoOfficial/PascalVice/issues/new/choose"><img src="docs/art/btn-issues.svg" alt="Report an issue" width="204"></a>
</p>
<p align="center">
  <a href="CONTRIBUTING.md"><img src="docs/art/btn-contribute.svg" alt="Contribute: code, docs, testing" width="204"></a>
</p>

<br><br>

**PascalVice is the official continuation of PascalVODKA**, maintained by Cheato and contributors. It runs your own copy of the supported Xbox Series title on Windows through Direct3D 12 — built around NVIDIA GTX 10-series (Pascal), mesh-shader emulation, and increasingly the older hardware the spec sheet left behind. The GTX 1080 Ti is the primary test card, not a guarantee of compatibility across the series.

[Showcase](#showcase) · [How it works](#how-a-frame-reaches-your-screen) · [Hardware floor](#hardware-floor) · [Download](#download-and-play) · [Tuning](#tuning) · [In the lab](#in-the-lab) · [Build & contribute](#build-and-contribute) · [Lineage](#project-lineage-and-attribution)

</div>

---

## Showcase

<p align="center">
  <img src="docs/art/showcase-1.svg" alt="01 Geometry: mesh shaders are emulated for Pascal by a d3d12.dll proxy that turns mesh draws into vertex and pixel work." width="1180">
  <img src="docs/art/showcase-2.svg" alt="02 Pacing: more frames than the GPU rendered with MVFG, FSR, XeSS and DLSS-G frame generation." width="1180">
  <img src="docs/art/showcase-3.svg" alt="03 Upscaling: FSR and XeSS built in, with render scales from 0.333x to native and an optional frame-rate target." width="1180">
  <img src="docs/art/showcase-4.svg" alt="04 Legacy: baseline x86-64 engine, AVX1 fallback, Core 2 SSE4.1 translation and legacy barrier work for cards like RX 580." width="1180">
</p>

## How a frame reaches your screen

<table>
<tr>
<td align="center" width="50%">
  <img src="docs/art/showcase-upscale.gif" alt="Animated comparison: a low-resolution synthwave scene revealed as an upscaled sharp image as a slider moves across the frame" width="100%">
  <br><br>
  <b>Render small, show big.</b><br>
  <sub>FSR or XeSS takes the internal image from 0.333× up to native resolution. Pick a preset, or let the frame-rate target lower the render scale step by step until the frames arrive.</sub>
</td>
<td align="center" width="50%">
  <img src="docs/art/showcase-framegen.gif" alt="Animated timing diagram: solid rendered frames on the GPU row, with generated frames interleaved between real frames on the display row" width="100%">
  <br><br>
  <b>More shown than rendered.</b><br>
  <sub>MVFG, FSR and XeSS frame generation on the bundled runtimes; DLSS-G on RTX 40/50. Generated frames are paced between real ones while the engine reports rendered and displayed rates separately.</sub>
</td>
</tr>
</table>

## Hardware floor

<p align="center">
  <img src="docs/art/showcase-floor.svg" alt="Hardware floor signal board: NVIDIA Pascal tested, Maxwell 2 expected, Maxwell 1 and Kepler research, Fermi no practical path; AMD RDNA 2 to 4 experimental, RDNA 1 untested, Polaris and Vega in testing, GCN 3 and older research; CPUs Haswell and newer main engine, Sandy and Ivy v2 engine, Core 2 SSE4.1 in testing, older than SSE4.1 research only." width="1180">
</p>

The engine gates a device on **feature level 12_0**, **shader model 6.6** and **enhanced barriers**; cards without mesh shaders are handled by the `meshemu` proxy that ships as `engine/d3d12.dll`. The board above is the summary — here is the detail behind it.

<details>
<summary><b>Full compatibility tables and caveats</b></summary>

<br>

**NVIDIA**

| Generation | Example cards | Status |
| --- | --- | --- |
| Pascal · GTX 10 | GTX 1050 Ti – 1080 Ti, Titan Xp | **Primary target.** Tested on the 1080 Ti and players' cards (4 GB cards at 720p, #34). |
| Maxwell 2 · GTX 900 | GTX 970, 980, 980 Ti | Passes the raw gates per public D3D12 data; **not yet verified here**. 4 GB+ models are the ones to ask testers about. |
| Maxwell 1 · GTX 745/750/750 Ti | 2 GB cards | Reports feature level 11_0; would need a feature level 11_0 device path. Research. |
| Kepler · GTX 600/700 | GTX 780, 770, 680… | Feature level 11_0, SM 6.5, no enhanced barriers. Needs a FL 11_0 path, shader-model lowering and the legacy barrier path. Research. |
| Fermi and older | GTX 400/500 and before | Fermi is FL 11_0, SM 5.1 and has no enhanced barriers; the engine needs SM 6.6 DXIL shaders and enhanced barriers. No practical path without a shader-backend rewrite; GeForce 200 and older lack D3D12. |

**AMD**

| Generation | Example cards | Status |
| --- | --- | --- |
| RDNA 2–4 | RX 6000, 7000, 9000 | **Experimental** AMD/RDNA path; passes the gates. |
| RDNA 1 | RX 5000 series | Passes the gates on paper and in capability probes; **untested in game here**. |
| Polaris / Vega | RX 460–590, Vega 56/64, Vega VII | No enhanced barriers. The legacy barrier port (`feature/legacy-barriers`, PR #36) has rendered the world on an RX 580; **not in the current release**. |
| GCN 3 and older | R9 285/380, Fury, HD 7000, R9 200/300 | Legacy barriers, plus shader-model lowering below SM 6.6. Research. |

**CPUs**

| CPU class | Engine | Status |
| --- | --- | --- |
| Haswell / Excavator and newer (AVX2, x86-64-v3) | `engine/vodka.exe` | Default engine. |
| Sandy Bridge–Haswell / Bulldozer (AVX, x86-64-v2) | `engine/vodka-v2.exe` + translated title images | The launcher detects the CPU, picks the v2 engine and prepares `victory-ivb-*` images. Field-tested on an i5-2500K + GTX 1050 Ti 4 GB (#34). |
| Core 2 Penryn (SSE4.1) | `engine/vodka-v1.exe` + `--target core2` images | In testing (PR #41): instruction tests and a Bochs CPU-model smoke test pass; full in-game run pending. |
| Older than SSE4.1 (Merom/Conroe, K10, Athlon 64) | - | Research only: `vodka-v1.exe` baseline engine exists (PR #41), but needs an SSE2/SSE3 lowering target and CPUID path. Very old CPUs will be CPU-bound. |

These are starting guidelines, not a support guarantee. Knowing the gates does not replace a run on your card — capability reports and tester logs are welcome in the issues.

</details>

## Download and play

<p align="center">
  <img src="docs/art/setup-steps.svg" alt="Three steps: verify the release checksum, extract and run PascalVice.exe, then press Play for first shader preparation with F9 and F10 in game." width="1180">
</p>

1. **Get the release.** Download the [latest release](https://github.com/CheatoOfficial/PascalVice/releases/latest) (v0.9.27 at the time of writing) and its `.sha256` companion. Verify the archive as described in the [player and troubleshooting guide](docs/support.md).
2. **Extract it.** Unpack the whole archive to a writable folder and run **`PascalVice.exe`**. If automatic discovery fails, use **Browse** to select your own local installation — the folder containing `game_scarlett_master.exe`.
3. **Press Play.** The first run prepares shaders; allow roughly 15–25 minutes depending on the system. In game, **F9** opens the performance display and **F10** opens settings.

- **Starting specs:** Windows 10 or 11, a GTX 10-series card with at least 4 GB of VRAM and a current driver, 16 GB of RAM and 20 GB of free space.
- **Updating:** builds from 0.9.23 onward check for and install updates automatically (the published 0.9.22 launcher did not). After an update, the new copy carries your saves, settings and prepared cache — once it starts and shows your saves, the old folder can be deleted. See [how updates work](docs/support.md#updating-pascalvice).
- **Older CPUs:** on CPUs without AVX2 the launcher picks the v2 engine and prepares translated images automatically; a CPU without AVX is not supported by the release. Read the [legacy CPU guide](docs/legacy-avx1-cpu.md) for what has actually been tested.

## Tuning

Almost everything lives in the launcher, and **F10** in game shows the live settings overlay (VSync, upscaler, render scale, frame generation, sharpening).

<p align="center">
  <img src="docs/art/tuning-ladder.svg" alt="Render scale ladder from native 1.0x to ultra performance 0.333x, plus the frame-rate target loop and frame generation caps." width="1180">
</p>

| Row | What it does |
| --- | --- |
| **Upscaling** | Native, Quality, Balanced, Performance or Ultra performance (1.0× down to 0.333×). |
| **Upscaler** | Auto, FSR or XeSS. |
| **Frame generation** | Off, 2×, 3× or 4×. Use XeSS for 3×/4×. The NVIDIA/AMD path is experimental and requires the bundled runtime. |
| **Frame generator** | Auto, MVFG (built in), XeSS or FSR. |
| **Frame-rate target** | Off, your screen's refresh rate, or 60/90/120/144/165/240 fps *shown*. It lowers render scale, then detail, step by step. |
| **Hang workaround** | Off, On (slower) or Light (indexed drawing off) for GTX 10 `0x887A0006` hangs. |
| **Textures, shadows, crowds, VSync, night lighting** | Lighter or heavier presets for smaller cards; see the launcher hints for the trade-offs. |

Use the [benchmark protocol](docs/benchmarking.md) when comparing settings, and the [support guide](docs/support.md) before reporting a regression.

## Known limits

- **GTX 10-series hangs (`0x887A0006`)** can still happen. The **Hang workaround** helps on many saves but is not a proven fix and costs performance (about 16% fps in the first comparison for On). **Light** is faster but less tested; if it still crashes, use On.
- **Indoor haze and bright specks** remain open issues. The experimental `alpha_air` setting reduces them but can wash out contrast and auto-exposure.
- **RX 580 / Polaris, Vega, Maxwell 1, Kepler and Core 2** paths are in testing, not part of the current release. See [In the lab](#in-the-lab).
- **First start is slow** (shader preparation) and updates copy the prepared cache. That wait is expected.

## In the lab

<p align="center">
  <img src="docs/art/in-the-lab.svg" alt="In the lab tracks: CPU floor, GPU floor, and launcher/high-end scaling with open draft PRs." width="1180">
</p>

**Shipped in 0.9.27:** CPU-side lock fast paths, worker scaling and hash-map cleanups (#50, #82, #113-#118, #121, #124-#126, #129-#131, #134-#135, #137, #141, #144, #146, #148, #150-#151, #153-#154, #156-#158, #163, #166, #168, #170, #173), frame-rate target multiplier clamp and persisted settled rungs (#161, #164, #171), and the indirect-barrier diagnostic (#138), plus the 0.9.26 items. See the [0.9.27 changelog](CHANGELOG.md#0927-2-january-2027).

**Merged, not released:** Shader translation now uses FxHash collections in several analysis passes, including IR liveness, scalar-copy tracking and wave simulation. The shader unit suite passed; in-game impact has not been measured. The launcher updater also preserves a destination folder that appears during installation (covered by a Windows regression test). See [Unreleased](CHANGELOG.md#unreleased-after-0927).

**Draft PRs and experiments (not merged, not in a release):**

| Experiment | Where it stands |
| --- | --- |
| Core 2 CPU floor | Draft PR [#41](https://github.com/CheatoOfficial/PascalVice/pull/41) — baseline `vodka-v1.exe`, Core 2 SSE4.1 lowering, Bochs CPU-model smoke test passed, in-game run pending. |
| Legacy barriers (RX 580, Polaris, Vega) | Draft PR [#36](https://github.com/CheatoOfficial/PascalVice/pull/36) — full RX 580 render at ~4.5–7 fps (2560×1080), legacy barrier translation in testing. |
| Maxwell 1 (GTX 745/750/750 Ti) | Draft PR [#45](https://github.com/CheatoOfficial/PascalVice/pull/45) - retries D3D12 device creation at FL 11_0 when FL 12_0 fails, logs the accepted feature level, and extends WARP tests to the SM 6.6, mesh-tier, enhanced-barrier and direct-heap root-signature gates; no real 750 Ti run yet. |
| Kepler (GTX 600/700) | Still needs the FL 11_0 device path, shader-model lowering below SM 6.6 and legacy barriers — research. |
| Launcher presets and Auto | Draft PR [#44](https://github.com/CheatoOfficial/PascalVice/pull/44) — Preset row (Auto on this PC, Potato 60 shown, Low, Balanced, Quality, Ultra, Custom); unit tests and a Win32-driven UI check pass, not in a release. |
| High-end PC scaling (RTX 5090 / 256 GB class) | Draft PRs [#49](https://github.com/CheatoOfficial/PascalVice/pull/49) (larger kept-mip, inflate and DStorage cache tiers, opt-in `VICE_CONSOLE=series-x` test override) and [#51](https://github.com/CheatoOfficial/PascalVice/pull/51) (1440p/2160p resolution suggestions); unit tests pass, GPU validation pending. Shipped in 0.9.27: [#50](https://github.com/CheatoOfficial/PascalVice/pull/50) engine worker scaling on 16+ logical CPUs / 32 GiB+ RAM and the lock fast paths #113-#118, #121 (see the 0.9.27 changelog). |
| Native mesh shaders on Turing (GTX 16 series) | Draft PR [#195](https://github.com/CheatoOfficial/PascalVice/pull/195) adds an opt-in path that uses the system D3D12 runtime instead of the mesh emulation proxy. Unit tests pass; still needs a GTX 1660 Super run that reaches the world with native mesh shader support. |
| XeSS frame generation on NVIDIA/AMD | Draft PR [#63](https://github.com/CheatoOfficial/PascalVice/pull/63) adds explicit 3× and 4× with the bundled XeSS runtime. Configure it before launch. Real GPU validation is pending. |
| Pre-SSE4.1 CPUs (Merom/Conroe, K10, Athlon 64) | Research only - baseline `vodka-v1.exe` exists with PR #41, but the translator and loader need an SSE2/SSE3 lowering target and CPUID path. Not started; very old CPUs will be CPU-bound. |
| Fermi and older GPUs | Not planned - Fermi is FL 11_0 / SM 5.1 / no enhanced barriers; the engine needs SM 6.6 DXIL + enhanced barriers. GeForce 200 and older have no D3D12. |
| Single-file launcher | A self-extracting single-exe prototype exists; packaging will follow a release built with the Core 2 engine. |

If you have a GTX 900, RX 5000, RX 580 or Core 2 machine, capability probes and short logs are exactly the reports that move these forward.

## Build and contribute

**Testers, documentation contributors, developers and people working with coding agents are welcome.** A reproducible report on older hardware is as useful as a patch.

<p align="center">
  <img src="docs/art/contributor-flow.svg" alt="Contributor loop: report or measure, branch, run the smallest test, open a draft PR with evidence, then review and ship." width="1180">
</p>

- **Test or report:** search [existing issues](https://github.com/CheatoOfficial/PascalVice/issues?q=is%3Aissue), then submit a [bug report, benchmark, or feature request](https://github.com/CheatoOfficial/PascalVice/issues/new/choose). Follow the [benchmark protocol](docs/benchmarking.md) for comparisons.
- **Send a patch:** read the [contributor guide](https://github.com/CheatoOfficial/PascalVice/blob/main/CONTRIBUTING.md), fork the repo and open a [pull request](https://github.com/CheatoOfficial/PascalVice/pulls) against `main`. Use a draft for work that isn't ready for review.
- **Work with an agent:** use the checked-in [AGENTS.md](https://github.com/CheatoOfficial/PascalVice/blob/main/AGENTS.md) for repository conventions, safe test boundaries and evidence requirements. A human contributor owns the result.
- **Build:** use the pinned Rust toolchain, MSVC C++ Build Tools and a Windows SDK with DXC. From the repository root run `Build.cmd`; the local package is written to `dist\PascalVice`. See the [build and source map](docs/development.md) for commands, outputs and caveats.
- **Report a security issue:** use [private vulnerability reporting](https://github.com/CheatoOfficial/PascalVice/security/advisories/new); see the [security policy](https://github.com/CheatoOfficial/PascalVice/blob/main/SECURITY.md).

## Project lineage and attribution

1. The original PascalVODKA integrated [pascal-gtx10](https://github.com/cicicitroen/pascal-gtx10) into VODKA, which came from the larp and VIctory compatibility-layer lineage. The original line is preserved through [v0.9.17](https://git.chea.to/cheato/PascalVODKA/src/tag/v0.9.17).
2. Fahad0141's [BudgetVice](https://github.com/Fahad0141/budgetvice) forked PascalVODKA, moved to a newer VODKA base and added its own performance and compatibility work. PascalVODKA reintegrated that work in its `-pv` releases. When PascalVODKA restored its own version numbering, [1.0.0-pv20](https://git.chea.to/cheato/PascalVODKA/releases/tag/v1.0.0-pv20) became v0.9.18.
3. Development now continues as **PascalVice**. See [CREDITS.md](CREDITS.md) for attribution, including [deVIant-2](https://github.com/DanShag/deVIant-2), [Tequila](https://github.com/recompdev/tequila), RUM and other upstream contributors. [Historical engineering notes](docs/history.md) distinguish inherited results from current testing.

- **Canonical repository:** [GitHub](https://github.com/CheatoOfficial/PascalVice) for development, releases, issues and PRs.
- **Source mirror:** [Cheato Git](https://git.chea.to/cheato/PascalVice). Mirrors may lag; file new reports on GitHub.
- **Legacy archive:** [Cheato Git PascalVODKA](https://git.chea.to/cheato/PascalVODKA).
- **Website:** [chea.to](https://chea.to/).

The workspace is **GPL-3.0-or-later**; see [LICENSE](LICENSE), [NOTICE.md](NOTICE.md) and [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt). Supply your own authorized game files. Do not share game files, saves, proprietary assets or links to leaked material. PascalVice is an independent project and is not affiliated with the game's developers or publisher.
