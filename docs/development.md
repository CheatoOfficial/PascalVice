# Development and source map

Use the [canonical GitHub repository](https://github.com/CheatoOfficial/PascalVice) and its `main` branch for new work. See the [contributing guide](https://github.com/CheatoOfficial/PascalVice/blob/main/CONTRIBUTING.md) before submitting a patch.

## Build environment

- Windows x64, [rustup](https://rustup.rs), and Visual Studio C++ Build Tools with the Windows SDK. Use the version and target pinned in [rust-toolchain.toml](https://github.com/CheatoOfficial/PascalVice/blob/main/rust-toolchain.toml), not a global toolchain override.
- The engine build needs the DirectX Shader Compiler (`dxc`) and Windows resource compiler (`rc`). If automatic lookup fails, set `DXC` or `RC` to the corresponding executable.
- The [packaging script](https://github.com/CheatoOfficial/PascalVice/blob/main/scripts/build.ps1) fetches and verifies pinned runtime dependencies. Cargo builds with the committed lockfile. No game files are needed to compile or package the repo.

## Build a local package

From the repo root on Windows, run `Build.cmd` (it pauses before exiting), or invoke the packaging script directly:

```powershell
powershell -NoProfile -File .\scripts\build.ps1
```

It recreates `dist\PascalVice\` and writes `dist\PascalVice-<version>.zip` plus `.zip.sha256`. Don't keep saves or settings in this generated directory. When testing on real hardware with permission, copy the output to a separate test folder first. `-NoAvx2Engine` is for a fast developer build only and omits the secondary engine. A source build generates its replacement shaders locally; the 0.9.22 release used a separately staged shader set (see [credits](../CREDITS.md)). Don't assume a local ZIP is identical to the published v0.9.22 `.7z`.

### Release format for launcher updates

Publish the tested, complete `PascalVice-<version>.zip` as an uploaded binary asset on a stable GitHub release tagged `v<version>` (three numeric components). It must have one top-level `PascalVice/` folder and include `PascalVice.exe`, `engine/`, and the bundled tools and notices. Use the build script's ZIP and attach the checksum for manual users. The updater checks the asset digest returned by GitHub; source archives, prereleases, old PascalVODKA packages and files without a GitHub digest are not update candidates.

## Source map

[MAP.md](https://github.com/CheatoOfficial/PascalVice/blob/main/MAP.md) lists every part of the repository. The main areas:

| Area | Location |
| --- | --- |
| Windows launcher and settings choices | [apps/vice](https://github.com/CheatoOfficial/PascalVice/tree/main/apps/vice) · Cargo package `vice` |
| Engine and title integration | [apps/larp](https://github.com/CheatoOfficial/PascalVice/tree/main/apps/larp) · Cargo package `larp` |
| D3D12, mesh fallback, lighting, frame pacing | [crates/larp-gpu](https://github.com/CheatoOfficial/PascalVice/tree/main/crates/larp-gpu) |
| Shader translation and replacement sources | [crates/larp-shader](https://github.com/CheatoOfficial/PascalVice/tree/main/crates/larp-shader) · [shaders/replace](https://github.com/CheatoOfficial/PascalVice/tree/main/shaders/replace) |
| CPUs without AVX2 | [tools/ivb](https://github.com/CheatoOfficial/PascalVice/tree/main/tools/ivb) · [legacy CPU guide](legacy-avx1-cpu.md) |
| Historical/test notes | [history](history.md) · [startup frame-heap race](startup-frame-heap-race.md) · [optional title fixes](title-fixes.md) |

## Select checks that fit the change

```powershell
cargo fmt --all -- --check
cargo check --locked -p vice
cargo test --locked -p vice
cargo test --locked -p larp-gpu --lib -- --test-threads=1
```

These are examples, not a claim that every command passes on every host or commit. Use tests for the crate you changed. Report any missing SDK/compiler, pre-existing failures, or runtime coverage you couldn't obtain. For shader changes, check compilation, cache invalidation, and selected replacement in a controlled run. For graphics and performance claims, use the [benchmark protocol](benchmarking.md).

## Comparing settings inside one game session

Set `LARP_LIVE_SWITCHES = <file>` in the launcher's ini. The engine rereads that file while the game runs, so two settings can be compared in the same place without a restart. Write every value out each time: removing a line does not undo it.

| Line | Effect |
| --- | --- |
| `<name>=0` or `<name>=1` | Turns a switch from the list in `crates/larp-gpu/src/live.rs` off or on |
| `mesh_indexed=0` or `=1` | Indexed mesh drawing, where `LARP_MESH_INDEXED` allows it |
| `drain=<n>`, `off` or `default` | How many emulated mesh draws may be in flight. Works only if `LARP_MESH_DRAIN` was set at launch |
| `drain=<n>@<program,program>` or `@all` | The same for the named programs only |

## Diagnostics

These switches are off by default, start with `LARP_LOG_` (runtime-only in the pipeline cache manifest),
and do not change game behaviour.

| Switch | Output |
| --- | --- |
| `LARP_LOG_PHONE_LUX=1` | Every 5 s after the title's lux-compression pass (`ComputeLuxCompressionInfoSmooth`, `3fe821a8916a4564`) is dispatched, logs the four floats of its small buffer bindings (expected `[L, 1/L, 8, 1/8]`, `L` the lux level from 0 to 256) with `floor_boost = max(1, L/24)` and `emissive_boost = max(1, L^2.5/2048)`, plus a one-time list of the pass's used bindings. Used to size the phone-screen floor (`LARP_PHONE_FLOOR`). |
