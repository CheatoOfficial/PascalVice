# Player and troubleshooting guide

GitHub is the current home for [downloads](https://github.com/CheatoOfficial/PascalVice/releases/latest) and [support issues](https://github.com/CheatoOfficial/PascalVice/issues/new/choose). The v0.9.22 archive and executable still use the PascalVODKA name. See [release notes](../CHANGELOG.md) and the [archived 0.9.22 instructions](pascalvodka-0.9.22-README.md) for version-specific context.

## Verify and install 0.9.22

<p align="center">
  <img src="art/setup-steps.svg" alt="Three steps: verify the release checksum, extract and run PascalVice.exe, then press Play for first shader preparation with F9 and F10 in game." width="1180">
</p>

Download both assets from the [official v0.9.22 release](https://github.com/CheatoOfficial/PascalVice/releases/tag/v0.9.22). In PowerShell, from the download folder:

```powershell
$archive = 'PascalVODKA-0.9.22.7z'
$expected = ((Get-Content -LiteralPath "$archive.sha256" -Raw).Trim() -split '\s+')[0]
$actual = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash
if ($actual -ne $expected) { throw 'Checksum mismatch; do not extract or run this download.' }
```

Extract the full archive to a writable folder. Start `PascalVODKA.exe`, select your authorized local game installation if necessary, and press **Play**. Let first-run shader preparation finish. Allow about 15–25 minutes on a typical first run; the time varies. If updating, back up `data` and your launcher settings first. Test a fresh extraction separately before mixing files between versions.

## Updating PascalVice

The published **0.9.22** build must be updated manually. In builds with the new launcher, **PascalVice.exe** checks GitHub for a newer stable release at startup. Use **Check for updates** to check again. Nothing downloads or installs without your confirmation. To turn off the startup check, create an empty `PascalVice.update-off` file next to the launcher; the button still works.

After approval, the launcher downloads the official versioned ZIP and verifies its size and SHA-256 against GitHub's release metadata. It installs in a new sibling folder, copies the launcher configuration and default `data` folder, and opens the new launcher. Keep using that new copy; old shortcuts still open the old launcher. The old folder remains available as a rollback. Default saves in the two folders are independent after the update, and prepared shaders are copied if the drive keeps at least 10 GB free. The new version checks them and prepares only what changed; otherwise it prepares all of them again. Absolute custom save/cache paths stay as configured; relative custom paths or linked default saves require a manual move. The old folder still holds several GB of shaders. You can delete it once the new version starts and shows your saves, unless a custom save or cache path in `PascalVice.ini` points into it.

For a manual upgrade from PascalVODKA, download and extract the new release into a new folder, copy your backed-up `data` and `PascalVODKA.ini` beside `PascalVice.exe`, then launch it. It reads `PascalVODKA.ini` (or the older `vice.ini`) when `PascalVice.ini` is absent. Check custom paths before playing if you used them.

## Common problems

<p align="center">
  <img src="art/support-flow.svg" alt="Player support flow: still preparing, 0x887A0006 freeze, VRAM or late textures, and what to redact before posting." width="1180">
</p>

| Symptom | What to check or report |
| --- | --- |
| Does not launch or stays on shader preparation | Report whether it is a fresh or warmed cache, how long it ran, the last progress message, and relevant lines from `logs\last.log`. If using a CPU without AVX2, see the [legacy CPU guide](legacy-avx1-cpu.md) and check `logs\translate.log`. |
| Freeze or exit with `0x887A0006` | Record exact time in the world, scene, driver, and whether **Hang workaround** was on. It is off by default, can cost about 16% FPS in the recorded 1080 Ti test, and is not a fix. If you can safely retry, add `LARP_D3D12_DRED = 1` to `PascalVice.ini` (`PascalVODKA.ini` in 0.9.22) and keep a redacted excerpt around the error. |
| White specks or blue haze indoors | Report location, time of day, lighting preset, and matched captures if possible. No verified fix is available in 0.9.22. |
| Lower FPS or changed image quality | Include output and render resolution, upscaler and mode, frame generation, and target FPS. Disable the frame-rate target for a fixed-settings comparison. Read the [benchmark protocol](benchmarking.md). |
| Unsupported GPU | A GTX 1080 Ti result does not generalise to every GPU. The RX 580 and other GPUs without enhanced barriers are not supported by 0.9.22. |

## Upscaler and frame generation runtimes

The package carries AMD's FidelityFX SDK 2.4.0 runtime (upscaler 4.1.2, frame generation 4.0.2), Intel's XeSS SDK 3.0.2 and NVIDIA Streamline 2.14.16 support (the NVIDIA DLLs are not redistributed). AMD's loader picks the newest FSR upscaler the card offers: FSR 4.x on supported AMD cards (the SDK 2.4.0 notes list RDNA 2 / RX 6000 and newer; RX 6000 has not been verified with PascalVice yet), otherwise FSR 3.1 on GTX 10, RX 580, RDNA 1 and other cards. FSR frame generation runs at 2x only (one generated frame per real frame). XeSS frame generation runs at 2x to 4x on NVIDIA and AMD cards with the bundled `libxess_fg.dll` 1.3.1.78: the 2x cap Intel sets off Arc is lifted in memory and the extra frames are paced (`LARP_XESS_MFG_UNLOCK=0` and `LARP_XESS_FG_PACING=0` turn those off); other DLL builds keep Intel's cap. The engine logs name the versions the runtimes offer.

## Known problems and what we know so far

Measured on a GTX 1080 Ti unless noted. Other cards can behave differently.

**The card stops with `0x887A0006`**

- The cause is not known and there is no fix yet. It has been reported on GTX 1070, 1080 and 1080 Ti cards.
- If it happens to you, set **Hang workaround** to **On** in the launcher. It makes the card wait after every 8 emulated mesh draws (`LARP_MESH_DRAIN = all:8`). Three GTX 1080 Ti owners played longer or got past a crashing scene with it, but it is not proven to prevent the crash.
- It costs frame rate: a frame took 40.8 ms without it and 44.2 ms with it in one spot. An earlier test lost about 16% FPS.
- `LARP_MESH_DRAIN = all:32` costs almost nothing, but it did not hold: one player's card still stopped twice with it.
- `LARP_MESH_INDEXED = 0` is not a fix either. One player crashed later with it, but still crashed.

**Long stops on the first start.** Some of the game's graphics pipelines are built the first time they are drawn, and the game waits for them. This can stop the picture for several seconds in a new install. It is much rarer once an install has drawn a place before.

**Freezes with a frame-rate target.** Each time the target lowers the render scale, the picture can stand still for 1.1 to 1.4 seconds. Turn **Frame-rate target** off if this bothers you.

**Bright specks indoors by day.** These are floating dust lit too strongly. A limit on that light removed them in one motel room and is being tested; it is not in 0.9.22.

**Dim phone screen in dark rooms by day.** We can reproduce it. There is no fix yet.

## Before you post a report

Opt-in **Share stats** is off by default and is not needed to submit a useful issue. Record the exact release or commit, GPU/VRAM, CPU, driver, Windows build, steps, expected/actual result, and whether the result repeats. Before posting, remove private paths, usernames, tokens, install IDs, and unrelated content. Don't attach game files, saves, proprietary shaders, binaries or full memory dumps. Use the [private reporting channel](https://github.com/CheatoOfficial/PascalVice/security/advisories/new) for software vulnerabilities.
