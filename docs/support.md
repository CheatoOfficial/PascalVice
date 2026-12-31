# Player and troubleshooting guide

GitHub is the current home for [downloads](https://github.com/CheatoOfficial/PascalVice/releases/latest) and [support issues](https://github.com/CheatoOfficial/PascalVice/issues/new/choose). The v0.9.22 archive and executable still use the PascalVODKA name. See [release notes](../CHANGELOG.md) and the [archived 0.9.22 instructions](pascalvodka-0.9.22-README.md) for version-specific context.

## Verify and install 0.9.22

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

| Symptom | What to check or report |
| --- | --- |
| Does not launch or stays on shader preparation | Report whether it is a fresh or warmed cache, how long it ran, the last progress message, and relevant lines from `logs\last.log`. If using a CPU without AVX2, see the [legacy CPU guide](legacy-avx1-cpu.md) and check `logs\translate.log`. |
| Freeze or exit with `0x887A0006` | Record exact time in the world, scene, driver, and whether **Hang workaround** was on. It is off by default, can cost about 16% FPS in the recorded 1080 Ti test, and is not a fix. If you can safely retry, add `LARP_D3D12_DRED = 1` to `PascalVice.ini` (`PascalVODKA.ini` in 0.9.22) and keep a redacted excerpt around the error. |
| White specks or blue haze indoors | Report location, time of day, lighting preset, and matched captures if possible. No verified fix is available in 0.9.22. |
| Lower FPS or changed image quality | Include output and render resolution, upscaler and mode, frame generation, and target FPS. Disable the frame-rate target for a fixed-settings comparison. Read the [benchmark protocol](benchmarking.md). |
| Unsupported GPU | A GTX 1080 Ti result does not generalise to every GPU. The RX 580 and other GPUs without enhanced barriers are not supported by 0.9.22. |

## Upscaler and frame generation runtimes

The package carries AMD's FidelityFX SDK 2.4.0 runtime (upscaler 4.1.2, frame generation 4.0.2), Intel's XeSS SDK 3.0.2 and NVIDIA Streamline 2.14.16 support (the NVIDIA DLLs are not redistributed). AMD's loader picks the newest FSR upscaler the card offers: FSR 4.x on supported AMD cards (the SDK 2.4.0 notes list RDNA 2 / RX 6000 and newer; RX 6000 has not been verified with PascalVice yet), otherwise FSR 3.1 on GTX 10, RX 580, RDNA 1 and other cards. FSR frame generation runs at 2x only (one generated frame per real frame). The engine logs name the versions the runtimes offer.

## High-end PC tuning (optional)

The launcher defaults target the tested 6 GB card. On a high-VRAM/high-RAM PC these optional engine switches can be added to `PascalVice.ini` in the `LARP_NAME = value` extras section the launcher writes (launcher extras override its built-in switches; inherited `LARP_*` environment variables are ignored by the launcher):

- `VICE_CONSOLE=series-x` (environment variable, set before starting `PascalVice.exe`): run both shader preparation and the game as Xbox Series X instead of the default Series S. This is an opt-in test override; Series X is not yet GPU-validated in PascalVice.
- `LARP_KEPT_MIPS_MB = <MiB>`: override the kept texture mip cache. The default is `target / 24`, clamped to 128 MiB..2 GiB now (an 8 GB card stays around 320 MiB; a 32 GB card can reach ~1.3 GiB). Untested on 16/32 GB cards; watch VRAM pressure and drop it if stability suffers.
- `LARP_DSTORAGE_CACHE_GB = <GiB>`: BCPack decoded-result cache on disk (not VRAM). The default now scales with installed RAM: 16 GiB up to 32 GiB RAM, 32 GiB above 32 GiB, 64 GiB above 64 GiB. The existing free-space floor still trims it (about 10% of the volume, clamped to 12..16 GiB); allow the free disk space if you raise it.
- `LARP_INFLATE_CACHE_MB = <MiB>`: decoded zlib working set in system RAM. The default is 192 MiB at 15+ GiB RAM, 512 MiB at 24+ GiB, 768 MiB at 48+ GiB, and 1.5 GiB at 128+ GiB; an explicit value is capped at 2048 MiB.
- `LARP_PIPELINE_WORKERS`, `LARP_PRELOAD_THREADS`, `LARP_IN_WORLD_PIPELINE_WORKERS`: pipeline compile worker counts. On 16+ logical CPUs with 32 GiB+ RAM the engine's own defaults scale up to 24 startup/hold workers and 3 in-world workers on a 32-thread / 256 GiB PC. The 0.9.24 launcher pins 4 / 4 / 2; lines in `PascalVice.ini` override those pins. Higher in-world concurrency can contend with the title's threads; test one change at a time.
- `LARP_THIN_THREADS` (default 8 on 32 threads, explicit up to 32) and `LARP_TEXEVENT_THREADS` (default 4, explicit 1..8) are list-translator and texture-event reader counts for testing multi-core scaling.

These knobs are optional and only source/unit tested; the large-card values still need GPU validation on a 32 GB card. The 8 GB kept-mip default is unchanged. Keep a log and change one setting at a time.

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
