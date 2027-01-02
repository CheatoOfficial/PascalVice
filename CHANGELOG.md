# Changes

PascalVice continues PascalVODKA. For current downloads use [PascalVice Releases](https://github.com/CheatoOfficial/PascalVice/releases). The v0.9.22 archive and launcher still use the PascalVODKA name.

In the historical PascalVODKA numbering, 1.0.0-pv20 became 0.9.18 and 1.0.0-pv21 became 0.9.19. Earlier performance figures describe the builds and hardware named in their own entries, not the latest PascalVice release.

## Unreleased (after 0.9.27)

Merged into `main` since 0.9.27; no release has been built from these yet.

**Changed**

- Shader translation uses FxHash collections in structuring, wave-uniformity analysis, spill rewriting, bitcode optimization, lane pairing, and lowering (#177-#183, #186, #187, #190, #192, #196, #198). PR #200 extends this to descriptor-uniformity memoization and mesh-barrier and LDS-read tracking. PR #205 uses FxHash for liveness and scalar-copy tracking in the IR skip-removal pass. The shader I/O, per-lane bit analysis, scalar-value analysis and wave simulation passes also use FxHash (#207, #210, #213, #214). Unit-tested (`larp-shader`: 359 passed, 8 ignored); no in-game speedup measured.

- Faster hash collections now cover shader half-view analysis (#220), GPU copyback (#223), and page and heap tracking (#224). Shader and GPU library suites passed. In-game performance is unmeasured.
- DirectStorage scheduling, streaming diagnostics, and the async call registry use FxHash collections (#226–#228). The HLE library suite passed 845 tests, with 7 ignored.
- Spill rewriting's replaced-value map (#239) and the constant-edge scan (#240) use FxHash. The shader library tests passed (359 passed, 8 ignored); no in-game speedup measured.
- The texture handle registries used while mip levels stream use an FxHash-style hasher (#243). The engine tests passed (381 passed, 2 ignored, with lighting split on, see #245); no in-game speedup measured.
- The translator's sets of shader hashes and fingerprints use an FxHash-style hasher (#246). The engine tests passed (381 passed, 2 ignored); no speedup measured in the translator.
- The pipeline manifest and the shader cache clean-up use FxHash collections (#248). The GPU library tests passed (3088 passed, 107 ignored); no speedup measured.
- The kept-texture store, texture maintenance and the host-object counter use FxHash collections (#249, #250). The GPU library tests passed (3088 passed, 107 ignored); no speedup measured.
- The cross-queue fence slot set is read under a shared lock (#255), and object names are no longer decoded when they are neither kept nor traced (#258). The GPU library tests passed (3088 passed, 107 ignored); no speedup measured.
- The null-view counters and the ray tracing prebuild memo use the shared fast hasher (#260, #261). The GPU library tests passed (3088 passed, 107 ignored); no speedup measured.
- The runtime sets of pipeline descriptions already noted use the shared fast hasher (#263). The GPU library tests passed (3088 passed, 107 ignored); no speedup measured.

**Fixed**

- The launcher updater now preserves an existing destination folder if it appears while a release is being staged.
- The launcher updater checks the free space on its drive before downloading and says how much an update needs, instead of stopping partway on a full drive (#120).
- The launcher updater removes the temporary folder of an earlier update that was cut off, for example by a power cut, once it is a day old (#120).
- Split texture barriers keep their `SPLIT` half alone when the engine widens them for copies; it used to add a copy stage, which D3D12 does not allow. Ported from Tequila (BUZZARDGTA, recompdev#620). Not linked to a particular report.
- A thread that waits for a fence without an event no longer misses its signal when the same batch also sets the fence back. Ported from Tequila (BUZZARDGTA, recompdev#624). Not linked to a particular report.
- Opening or closing the phone no longer makes the game restart its exposure, which changed the picture's brightness in one jump. `LARP_PHONE_EXPOSURE = 0` restores the game's own behaviour. From Tequila (BUZZARDGTA, recompdev/tequila#632).

**Pending drafts - not merged, not in a release**

- Legacy resource barriers for devices without enhanced barriers (draft PR #36): RX 580 reached the world with legacy
  barrier translation; in testing and not merged.
- CPU floor beyond AVX1 (draft PR #41): a baseline x86-64 engine (`vodka-v1.exe`), `--target core2` translation to
  SSE4.1/SSSE3/SSE2 images for Core 2 and older CPUs, and launcher/loader selection. Native instruction tests and a
  Bochs CPU-model smoke test pass; the in-game Core 2 run has not been done.
- Launcher presets and hardware-aware Auto (draft PR #44): a Preset row with Auto (this PC), Potato (60 shown), Low,
  Balanced, Quality, Ultra and Custom; `cargo test -p vice` passes and the built window was driven through its preset
  and row-edit paths with Win32 messages. Not merged or tested in a release package.
- FL 11_0 device creation fallback (draft PR #45): when `D3D12CreateDevice` at FL 12_0 fails, the host retries at
  FL 11_0 before refusing; the Shader Model 6.6 and enhanced-barrier checks are unchanged. WARP tests pass; not yet run
  on a Maxwell 1 card (GTX 750 Ti), and no compatibility claim is made.
- High-end PC scaling (draft PRs #49, #51): larger kept-mip, inflate and DStorage cache tiers plus an opt-in
  `VICE_CONSOLE=series-x` test override (PR #49, with optional tuning notes in `docs/support.md`); and 1440p/2160p Auto
  resolution suggestions clamped to the screen (PR #51, coordinated with PR #44's presets). Unit tests pass; GPU validation
  pending. Not merged, not in a release.
- Phone-screen floor gate fix (draft PR #71): applies `LARP_PHONE_FLOOR = 1` under the default Night lighting =
  Correct; unit tests pass, retest built and running in the test package.
- Phone lux diagnostic (draft PR #72): opt-in `LARP_LOG_PHONE_LUX=1` logs the title's lux buffer `[L, 1/L, 8, 1/8]`
  every 5 s with the floor and emissive boost ratios and a one-time used-binding list. Off by default; unit tests pass
  and GPU-tested in game (L 256 outdoors at noon, 13.6 in the motel room). Not merged, not in a release.
- XeSS frame generation 3x/4x off Intel Arc (draft PR #63): unlock and pacing work, not live-tested. Not merged.
- Mesh and draw recording optimizations for low-core and high-core CPUs (draft PR #61): tests pass, GPU validation
  pending. Not merged.
- Repository moderation guard for malware lures and prompt injection (draft PR #54): deterministic scanner with unit
  tests; not enabled and not merged.
- Native mesh shaders on Turing (draft PR #195): opt-in `LARP_MESH_PROXY = 0` uses the system D3D12 runtime instead of the bundled mesh emulation proxy. The default is unchanged. Unit tests pass; a GTX 1660 Super run is still needed.

## 0.9.27 (2 January 2027)

**Changed**

- CPU-side hot-path lock fast paths and worker scaling: on 16+ logical CPUs with at least 32 GiB RAM the launcher now leaves startup/preload/in-world worker counts to the engine instead of pinning 4/4/2, while explicit `vice.ini` switches still override (#50); lock-free empty fast paths for descriptor `WAITING`/`MADE_LATE`/`STATED_LATE` (#113), texevents `OBJECT_UPLOADS` (#114), shadow `SNAPS` (#115) and host `RETIRED` bury (#116); xasync `CALLS` is an `RwLock` with an atomic empty fast path (#117); audio coprocessor `SEEN` is an `AtomicU64` (#118); the list `SPARE_STATES` mutex has an `AtomicUsize` empty/full hint (#121); the draw command-signature cache `MADE` is an `RwLock` with a read fast path (#124); and host `Batch::flush` reuses its ahead-ranges scratch buffer instead of allocating per flush (#125); thin `Front::put_with` reserves all command words upfront and skips redundant blob zeroing (#126); host `Batch::flush` moves gathered elements to `wide_for_each` without copying (#130); and `watch::ask_ahead` reuses thread-local page-interval scratch (#129); and draw `HEAP_PICKS` is an `RwLock<FastMap>` with per-heap mutexes (#131); descriptor `VIEWS` is an `RwLock` with read-side lookups (#134); and overlay barrier loops append directly via `append_bracket` without per-plane temporary vectors (#135); and resource `TARGETS_AT` is an `RwLock` with read-side lookup paths (#137). mips `PENDING_LOADED` is an `RwLock` with an `AtomicUsize` empty fast path (#141). Unit-tested; no in-game speedup claim yet.
- Pipeline name index `PIPELINE_NAMES` is an `RwLock<FastMap>` with a non-blocking `try_read` diagnostic lookup (#148).
- Pipeline blob `QUEUED` is an `RwLock<FastMap>` with an `AtomicUsize` empty fast path (#146).
- Pipeline `SHARED` is now an `RwLock<FastMap>` with a zero-clone read fast path and non-blocking diagnostic readers (#144).
- Descriptor staging `CHANGES` and descriptor `ENDED` release logs are now `RwLock`s, so reader paths share the lock while appends still take the write lock (#150, #151).
- Descriptor staging `NAMED` is now an `RwLock` with a shared read fast path for repeat view lookups, while inserts and invalidation keep the write lock (#153).
- Descriptor staging range indexes `RANGED`, `RANGED_ENTRIES` and `RANGED_PLACED`, the `OPEN_SETS` registry and descriptor `VIEW_HEAPS` are now `RwLock`s so change lookups and registry reads share the lock while inserts and removals keep the write lock (#154, #156, #157, #158).
- Frame-rate target clamps a requested frame-generation multiplier to what the generator can actually show (for example 3x/4x asked on 2x-capped MVFG/FSR), so a 60 shown target aims at 33.3 ms rendered rather than 50 ms (#161).
- Frame-rate target remembers its settled rungs in `data\target-state.txt` for the next start with the same target configuration, output resolution and generator cap, restoring them before world frames so repeated launches skip startup render-scale steps; the first run with a new configuration still steps (#164, #171).
- Host upload/copyback deduplication sets and copyback ticket maps use the existing FxHash `FastSet`/`FastMap` (#163), and the HLE xmem allocation registry uses a pointer-keyed hasher (#166). Mips maintenance compaction maps/sets, pipeline blob on-disk index shards and the pipeline root-signature cache use the same FxHash collections (#168, #170, #173).
- DirectStorage `LARP_DSTORAGE_ZLIB_RECLAIM` is now on by default on systems with at most 20 GiB RAM, keeping compressed data reclaimable under memory pressure; explicit `0`/`off`/`false`/`no` or on values still override. Live 16 GiB RAM / GTX 1060 6 GB run: working set 7.71-8.72 GiB, 0 hitches over 550+ frames, stable frame times (#82).

- Diagnostic: `LARP_LOG_INDIRECT_BARRIERS = 1` (off by default) logs `ExecuteIndirect` sites that follow a compute dispatch with no intervening barrier ordering indirect arguments. Reports the kind, stride, max count, argument address/length, the last writer and last barrier sync/access pair (up to 32 distinct sites per list). Conservative list-level audit for the GTX 10 `0x887A0006` indirect/BatchCull reports (#138).

## 0.9.26 (2 January 2027)

**Fixed**

- `larp-gpu` release builds compile again after the `built_made_matches_slots` cfg gate fix (#88, for #87).
- Launcher frame-generation labels fixed: 3x/4x choices now read `Intel Arc XeSS` and the Frame generation row warns when the chosen generator caps at 2x (issue #67, PR #69).
- Shipped `ambient-live.txt` now uses `gloss=1`, `gloss_day=0.12` (was `1.5`, `0`) and `preset_night=0,0.01` (was `1,0.01`) so metallic paint and wheel rims keep sky reflections in daylight and contrast in shadow/night, and F10 **Night / contrast** gives deep shadows in unlit rooms (issue #106 comparison captures). With `preset_night=0,0.01` the ambient fill is off under that preset so unlit rooms go black and the metallic fix also holds at sunset/night; set `preset_night=1,0.01` if you prefer ambient fill there. `specular=0` and the other values are unchanged; in the default follow-file/Day modes lower `ambient=` for deeper night shadows/metallic contrast.

**Changed**

- CPU-side performance work (unit-tested, no in-game measurement claimed): draw `set_table_noted` guard with the BuiltMade mask and lock-free `ambient_count` (#87); stack/TLS scratch in `XMemMapPhysicalPagesScatter` (#91); lock-free mounted-drive mask in `files::translate` (#92); skip the tick-hold sleep when Reflex reports CPU-bound and back off refused sleep-mode changes (#93); 4-slot atomic Bink movie cache (#94); persistent 3-worker texture detile pool (#95); DirectStorage reader timing only with INFO logging and amortized cycle sampling (#96); bind-buffer trim hysteresis/cooldown with deferred oversized-indirect release (#97); cached steady-state Lift thread priority (#98); throttled SDL poll/hotplug cadence and cached PlayStation pad flag (#99); adaptive XMA decoder worker park (#100); `WaitOnAddress` DSP drain with last-completion wake and attached-image loader fast path (#101); same-frame saturation cache in texture job rounds (#102); adaptive bind-memo trial-probe backoff (1/16 to 1/128, reset on hit) (#105).
- Support guide additions: HDD storage guidance for late textures (`docs/support.md`, #62) and optional `ambient-live.txt` indoor-light and reflection notes (#108).
- Mesh proxy batching optimizations (#103, `third-party/meshemu/proxy/proxy.cpp` + rebuilt `bin/d3d12.dll`): deduplicates batched compute state, adds a `BatchAlloc` bump fast-path and diffs `FlushBatch` graphics arguments. Contributor GTX 1060 6 GB run showed clean picture parity and steady timing against stock; external hang behavior unchanged.
- Validation switch `LARP_FG_UNFOCUSED = 1`: lets frame generation present generated pictures while the game window is not foreground (off by default, so a background window still spends nothing on generated frames). Used by the background 1080p60 package validation, which must never take focus or input.

## 0.9.25 (1 January 2027)

**Added**

- Keys F7, F8 and F9 can be left to mods instead of the layer's own controls:
  `LARP_RESERVE_F7 = 1` leaves F7 to mods instead of toggling first person, `LARP_RESERVE_F8 = 1` leaves F8 instead of
  cycling vehicle camera auto-center, and `LARP_RESERVE_F9 = 1` leaves F9 instead of toggling the performance overlay.
  All three are off by default; a rebound key still works when a reserve switch is set. Not yet tried with a mod that
  uses them (FasterMP uses F8 and F9). (#37)
- `LARP_PERF_OVERLAY_COMPACT = 1` (also `true`, `on` or `yes`) hides the per-pool memory list in the performance overlay
  while keeping the total VRAM used, target and budget. Off by default. (#38)
- Opt-in `LARP_PHONE_FLOOR = 1` (also `on` or `true`) enables a constant 1/24 emissive floor on the phone-screen path,
  adapted from deVIant-2 0.4.6 (`73131f82`). Off by default; default shader output is unchanged, and day, indoor and
  night comparisons with it enabled are still to do. Under the default Night lighting = Correct it needs the
  draft gate fix in PR #71. (#64)

**Changed**

- Hot per-frame logging paths take no mutex once their message caps are reached, and two small ambient settings use
  atomics instead of locks: the indirect-light stand-in's "a stand-in for the indirect light" counter is atomic (#74);
  the mesh-drain per-program message and the diagnostic "said once" lists in the ray-tracing, host, buffer/readback,
  Ray Reconstruction and Streamline code skip their mutex after their first 16 (or 24/64) entries (#73, #75-#77, #80);
  the `LARP_AMBIENT` and `LARP_AMBIENT_SPECULAR` cells are lock-free atomics (#78); the mip pacing job list uses a
  stack array and the title-fix log throttle an `AtomicU64` (#79). No behavior change besides the capped log lists.
- Repository: restored the old PascalVODKA anti-malware comment guard and issue-log check GitHub Actions (#84).

**Fixed**

- Changing the launcher's Screen mode, Traffic and people density, Frame-rate target, Light hang workaround
  (`LARP_MESH_INDEXED = 0`) or Faster night lighting (`LARP_SKIP_PIPELINES`) no longer changes the pipeline cache
  identity. Those switches are runtime-only and do not change shader or pipeline descriptions, so toggling them keeps
  the same prepared pipeline cache. (#40)
- `LARP_RESERVE_F7`, `LARP_RESERVE_F8`, `LARP_RESERVE_F9` and `LARP_SKIP_INTRO` no longer change the pipeline cache
  identity either; they only affect gameinput key reservations or the bink intro skip. (#52)
- Twelve more runtime HLE switches no longer change the pipeline cache identity: `LARP_RESERVE_F5`,
  `LARP_DUALSENSE`, `LARP_HAPTICS_GAIN_DB`, `LARP_HAPTICS_LOG`, `LARP_PAD_EFFECTS_LOG`, `LARP_PAD_SECONDS`,
  `LARP_SDL_PATH`, `LARP_SKIP_BINK`, `LARP_AUDIO_ASYNC`, `LARP_AUDIO_PRIORITY`, `LARP_XMA_HOLD_MS` and
  `LARP_XMA_REFILL` only affect controller, audio or Bink runtime behavior, not shader or pipeline descriptions. (#58)
- Six CPU title-fix and diagnostic switches no longer change the pipeline cache identity: `LARP_CAR_DETAIL`,
  `LARP_OBJECT_ROOM`, `LARP_SPARE_JOBS`, `LARP_STEADY_AREAS`, `LARP_PARACHUTE_GUARD` and `LARP_TRACE_FOV`
  only patch the title's own code or write diagnostics; `LARP_VIGNETTE` stays hashed because it changes generated
  shader code. (#60)

**Docs**

- PARITY.md records a pre-0.9.18 save load on a GTX 1060 6 GB (driver 582.78) with 0.9.22 at 1280x720 FSR 0.33:
  5 h 04 m 42 s in exterior daylight gameplay, ending on the known `0x887A0006` card stop (not claimed fixed). (#39)
- PARITY.md and CARRY.md mark the F7–F9 reserve switches and the compact performance overlay as restored. (#46)
- Comments and the player guide now state the shipped FidelityFX SDK 2.4.0 runtime (upscaler 4.1.2, frame generation
  4.0.2): AMD's loader picks FSR 4.x on supported AMD cards (the SDK notes list RDNA 2 / RX 6000 and newer; RX 6000 is
  not yet measured with PascalVice) and FSR 3.1 elsewhere (GTX 10, RX 580, RDNA 1). FSR frame generation is 2x only. (#47)
- README showcase refresh: animated banner, feature panels, GIF demos, hardware floor board and an **In the lab** status table covering unreleased work and open draft PRs. (#43)
- README and guide infographics: centered showcase/buttons plus new setup, tuning, lab, CPU-fallback, benchmark, support and contributor diagrams across README and the player/developer docs. (#55)
- PARITY.md records that all 21 `Package` licence paths in THIRD-PARTY-NOTICES.txt are present in the 0.9.24 package; Fermi/older-GPU and pre-SSE4.1 CPU status notes updated. (#53, #55)

## 0.9.24 (31 December 2026)

- "Hang workaround" has a third choice, Light, which turns indexed mesh drawing off (`LARP_MESH_INDEXED = 0`). It is not a
  proven fix. On a GTX 1080 Ti, on one save that crashed in 8 of 8 runs without a workaround, it did not crash in any of
  5 runs of up to 8 minutes (one mostly indoors). In the first comparison a frame in the busiest part took about 47 ms
  with Light and 55 ms with On; the runs ended in different places. A player also crashed after about 3.5 hours with
  indexed drawing off, so if Light still crashes, use On.

## 0.9.23 (31 December 2026)

- Renamed the launcher, window and in-game labels to PascalVice and applied the violet launcher theme. New builds write `PascalVice.ini` and can still read prior settings files.
- Added startup checks and a **Check for updates** button for official stable GitHub releases. Installation requires confirmation, verifies the release ZIP, and opens a new copy while retaining the original. See the [update guide](docs/support.md#updating-pascalvice).
- An update takes the prepared shaders along if the drive has room, so the long first preparation is not repeated in full. Not yet tested with a real update.
- The upscaler, its mode, frame generation, the frame generator and sharpening can be changed in F10 again. The launcher locked them. A change made in the game stays, and the launcher shows it at the next start; another answer in the launcher replaces it. With a frame-rate target on, the upscaling mode and frame generation stay with the target. A `LARP_` line of your own in the settings file still locks its row. ([#1](https://github.com/CheatoOfficial/PascalVice/issues/1))
- Added a launcher row for VSync, off by default, and an 80% step to the upscaling mode in F10, which is the launcher's "Quality+".

**Fixed**

- Raising the simulation step limit (`LARP_SIM_STEP_CAP_MS`, 100 ms from the launcher) no longer changes unrelated
  parts of the game. The game keeps that number in one place for 64 instructions, only three of which limit a frame's
  time. The others, such as colour unpacking and fades, got a value 50 % too large. Values are now rounded down to 80,
  100, 125, 150, 200 or 250 ms. Not yet tested in the game.

- One broken value (NaN or infinity) in the bounced light or reflections no longer stays in the picture's
  history, so it is not carried from frame to frame. Ported from Tequila by way of SandyPascal. Not claimed to fix a particular report yet.

- The log now says, at most every 30 seconds, how often the game ran out of decoded sound while it still had some to
  decode. This is to help judge reports of crackling or missing sound. It changes no sound.

- Bounced light on matte surfaces far away (from roughly 80 m at 1920 pixels across) keeps more of its history, which
  should reduce flicker on far trees at dusk. Ported from Tequila by way of SandyPascal; not yet compared in the game.

- When the graphics card stops responding (0x887A0006), the launcher now offers to turn on "Hang workaround" for the
  next start. It does not ask if the workaround is on, or if your settings file has a `LARP_MESH_DRAIN` line of your own.

- F10 shows the resolution the game renders at before upscaling again: select "Upscaling mode" and see "Renders at".

- MVFG frame generation no longer compiles its shaders on the thread that shows the picture, which stopped the game for
  about half a second. They are compiled while the game loads, or in the background when MVFG is turned on in F10; the
  game's own frames are shown until they are ready.

- The frame-rate target freezes the picture less often on its way down. A change of render scale can make the game stand
  still for 1.1 to 1.4 s (8 of 11 such steps in our GTX 1080 Ti logs). While the game is more than 12 % over the target,
  two render-scale steps are now taken as one. Not yet tested in the game.

- The log now says when Windows has moved some of the game's card memory into ordinary memory, which is slow.
  `LARP_LOG_MOVED_MEMORY=0` turns it off.

- A new install now makes the pipelines our test runs drew while the game loads, instead of at their first use in play.
  The first start takes longer for it. `LARP_STARTER_PIPELINES=0` turns it off.

**Optional**

- `alpha_air=1` in `engine/ambient-live.txt` (or `LARP_AMBIENT_ALPHA_AIR = 1`) limits the light that see-through things
  such as floating dust take. It removed the bright specks by day in motel room 06 on a GTX 1080 Ti. Other places are
  not checked yet, so it is off by default. From deVIant-2 0.4.6 by DanShag.

## 0.9.22 (30 December 2026)

**Fixed**

- The launcher's help text for "Frame-rate target" was cut off.

**Optional**

- Launcher row "Hang workaround" (off by default), for the 0x887A0006 crash on GTX 10 cards. It sets
  `LARP_MESH_DRAIN = all:8`, which one player reports helped. It costs about 16 % fps on a GTX 1080 Ti and is not a
  proven fix. A `LARP_MESH_DRAIN` line of your own in `PascalVODKA.ini` still wins.
- `LARP_CAR_DETAIL = 0.5` reduces how far cars keep their finest parts. This can reduce draw calls at the cost of
  distant car detail. The accepted positive scale is clamped to 0.1–1.5. Unset, `0`, `off`, or `1` leaves the game
  unchanged. No speed gain is claimed yet.
- Three fixes to the game's own code, off by default. Two of our ten short test runs with them on ended in the GTX 10
  GPU hang (0x887A0006). That is too few to say whether they have a part in it. To try them, add to `PascalVODKA.ini`:
  - `LARP_STEADY_AREAS = 1`: cars far away no longer load and unload their finest detail every 0.4 s while a script
    looks at their place now and then.
  - `LARP_SPARE_JOBS = 1`: spare jobs when the game's own pool is used up, so that its workers do not all wait.
  - `LARP_OBJECT_ROOM = 1`: more room in the nearby-object and named-object pools.

Nothing here is a confirmed fix for the GTX 10 GPU hang or the indoor fog and specks.

## 0.9.21 (30 December 2026)

**Changed**

- The frame-rate target is Off by default. At 60 it lowered the upscaling mode by itself, a step at a time down to
  performance, whatever the player had picked. An install that already has "60 fps" saved keeps it: set it to Off once.
- The game window is titled "PascalVODKA by chea.to / Ausbloke", with the frame counters after it, and it and `vodka.exe`
  have the launcher's icon.
- The performance overlay, the F10 menu and the messages say PascalVODKA where they said BudgetVice. The credits stay.
- The launcher's "Full screen" answer says that it is borderless.
- On a CPU without AVX2 the launcher now translates the game's files by itself. Nothing has to be installed or started by
  hand any more; it picked the engine for these CPUs by itself already.

**Fixed**

- A runaway particle dispatch in explosions is held to a limit, so that it cannot hang the card. From deVIant-2 v0.4.5,
  with three smaller safety changes of theirs. This is not a fix for the usual hang (0x887A0006), which is still open.
- When the card hangs, the launcher no longer blames its memory or an overclock. Neither is the usual cause.
- The report written when the card hangs names the stopped draw in one more case where it was left blank.

## 0.9.20 (30 December 2026)

**Changed**

- The frame-rate target lowers render scale first, a step at a time to ultra performance, and only then the nine detail
  settings. On a GTX 1080 Ti at 3440x1440 the softest scale alone saved 5.8 ms of a 45.9 ms frame and all nine detail
  settings together 1.8 ms, so the old order gave up detail for next to nothing. The picture gets softer sooner.

**Fixed**

- CPUs without AVX2 (Intel before Haswell, such as an i7-3770) hung at "Starting the game". The game's own code needs
  AVX2 too, and the translator PascalVODKA 0.9.8 to 0.9.17 had for it (`tools\ivb`) was lost when the engine moved to
  BudgetVice's. It is back: double-click `tools\ivb\make-ivb-images.cmd` once per game build (it needs Python 3.12). The
  launcher says so before it prepares any shaders, and the engine stops with the reason instead of hanging.
  The translator is based on the prototype `qwowoodkdjdjrrbfj` shared in skuza-oss/vodka#815.
- Five shader replacements were refused at every start, with a wrong hint to unpack the download again: the package held
  another fork's copies of them. It now holds this engine's own.
- The report written when the card hangs (0x887A0006, not fixed yet) named the mesh draw before the one that stopped.
  `LARP_MESH_DRAIN` now covers the mesh draws those reports stop at; it is off, for testing, and costs about 10 % fps.
- The log no longer counts the switched-off `air` pass as a failure.

## 0.9.19 (30 December 2026, released as 1.0.0-pv21)

**Fixed**

- CPUs without AVX2 (Intel before Haswell, such as an i7-3770 or a Xeon E5-2689): `engine\d3d12.dll`, which both engines
  load, was built for AVX2 and stopped there with 0xC000001D in every version up to pv20. It is now built without that
  setting, and no slower on a GTX 1080 Ti. Not yet confirmed on such a CPU.

## 0.9.18 (29 December 2026, released as 1.0.0-pv20)

Released as PascalVODKA; pv1 to pv19 were called BudgetVice-pv. The notes of each pv release are in its `PV-NOTES.md`.

**New**

- `PascalVODKA.exe` has a Frame generator row: Auto (MVFG), XeSS (Intel) or FSR (AMD), and the package holds the files both need.
- An Upscaler row: Auto, FSR or XeSS.
- An Add-ons row: the Ultimate Edition and Vintage Vice City, on unless you pick Standard.
- The frame-rate target starts at 60 shown.

**Fixed**

- With XeSS as the frame generator, the frame-rate target counts the pictures XeSS really shows.

## 1.0.0-pv1 to pv19

**Fixed**

- The game no longer closes about five seconds after a start (0x80000003 at title+0x31F50): a call that would take
  memory from a frame heap the game has not laid out yet now returns having done nothing. With the race forced, 10 of
  10 starts stopped without the fix and 0 of 10 with it. From PascalVODKA PR #5; see docs/startup-frame-heap-race.md.
- The sun is no longer missing in about one launch in three: the lighting split (`LARP_LIGHTING_SPLIT`) is now off
  unless set to `1` (34 of 87 launches without the sun with it on, 0 of 86 with it off; no measured fps cost).
- No dark red shade on sunny orange ground: the indirect-light stand-in now adds the missing brightness as a whole
  colour instead of taking the larger value per channel (clearly reddened shade 17-25 % of the yard before, 5 % after;
  no frame cost). `LARP_AMBIENT_WHOLE=0`, or `whole=0` in `ambient-live.txt` while playing, brings the old way back.
  From PascalVODKA 284c2bd7.
- Runs on CPUs without AVX2: the engine is built for x86-64-v3 (AVX2, FMA), so such a CPU stopped at once. The package
  now also holds `engine\vodka-v2.exe`, built for x86-64-v2, and `vice.exe` starts it on a CPU without AVX2 or FMA
  (about 39 MB more in the download; `build.ps1 -NoAvx2Engine` leaves it out).

## 1.0.0 (24 December 2026)

The first version under this name. It is built on PascalVODKA. Where a number is not compared with PascalVODKA by name, it
is from this program without and with the change.

**New**

- `vice.exe`: asks for the game folder, resolution, quality, frame generation, textures, shadows, traffic and full
  screen, prepares the shaders and starts the game. It replaces the installer, the old launcher and the start scripts.
- A newer base: VODKA 0.9.1 and what PascalVODKA added up to 0.9.16.

**Faster and smoother**

- A test build of 23 December made 18.1 fps on average where PascalVODKA 0.9.13 made 14.3, and 6 frames of 0.1 s or longer
  instead of 26 (eight views, one run each; the video memory below is from the same runs). It did not have the fixes for
  stutter and loading below yet.
- The game's 3D models are drawn with less work: a whole frame takes 58.9 instead of 65.8 ms on the same route. The patch
  behind it, meshemu by JamieTheAnything and cicicitroen, was reworked for this: [what is new in
  it](https://github.com/Fahad0141/budgetvice/blob/main/third-party/meshemu/CHANGELOG.md).
- Two sets of fixes for long frames while driving: the worst 1 % rose from 8.0 to 9.4 fps with the first (together with
  three changes of VODKA 0.9.1), and from 10.0 to 11.9 fps with the second.
- Buildings and textures load sooner at 150 km/h: buildings typically have their full detail after 0.9 s instead of 2.0. This
  costs 1.6 fps there, a little less than half of it because more is drawn.
- Generated pictures reach the screen even when the card is full: 99 % of them in fast drives instead of 50 %.
- The game keeps its normal speed down to 10 fps; without this it goes into slow motion below 15.

**Better picture**

- Trees: 36 % less flicker while standing in the forest, with frame generation on.
- Generated pictures flicker less and keep narrow lights at night (in recorded frames).
- The city's own lights at night, and cleaner light indoors.
- Pieces of the ground that were missing are drawn, and far fewer floors, walls and roads are missing while shaders are
  still being prepared.

**Less memory**

- 4,502 MB of video memory where PascalVODKA 0.9.13 takes 5,589, and in 12 checks never over what Windows allows it
  (PascalVODKA: in 9 of 11). The pool for the game's render targets takes 889 MB instead of 1,346.

**Taken out**

- What only the base projects needed: their launcher, installer, Linux files, benchmark tools and upkeep documents.

[docs/history.md](docs/history.md) has every change in detail, with who wrote it and how to switch it off.
