# Repeatable graphics and performance tests

Use a workload you have permission to run and describe. Never publish game files, saves, proprietary assets or unredacted logs. Share an authorized, cropped capture or trace summary only where it adds evidence.

<p align="center">
  <img src="art/benchmark-protocol.svg" alt="Matched benchmark protocol: same route, same settings, A-B-B-A alternate runs, separate rendered and shown rates, keep raw logs." width="1180">
</p>

1. Write down the exact baseline and candidate build or commit. Use the same GPU/VRAM, CPU, driver and OS. Note power or thermal limits, output and internal resolution, upscaler, frame-generation mode, FPS cap, and every override.
2. Change one variable. Use the same cache state, scene, route, time of day, camera, and sampling interval; record run counts and order. Warm each build before measuring steady-state, or explicitly measure cold start separately. Alternate runs where practical.
3. Report rendered FPS and frame time separately from presented/displayed FPS. Include median frame time, the definition and value of any low percentile, and obvious long gaps. Include GPU frame time only if the same instrumentation was enabled for both arms; note overhead or missing counters.
4. Pair numbers with a visual comparison at matched camera, lighting, and exposure. Check geometry, lighting, particles and obvious flicker as relevant. Report missing coverage instead of generalising.
5. For stability, list sessions, time actually spent in the world, failures, time to first failure and error codes, and normal exits. A short clean run is a smoke test, not a hang fix. Don't leave intrusive or long-running tests on someone else's PC without approval.

## Result format

| Field | Record |
| --- | --- |
| Baseline and candidate | Release tags or commit IDs; changed variable |
| Hardware and software | GPU/VRAM, CPU, RAM, driver and OS |
| Workload and settings | Scene, route, input/output resolution, frame generation, upscaler, preset and overrides |
| Method | Cold/warm cache, repeat count, order, sampling duration, instrumentation |
| Result | Per-run results or summary with range and sample count; frame time and rendered/presented rates labelled |
| Regressions and limitations | Visual trade-offs, failures, unmatched conditions, any tests not run |

Post a [benchmark or compatibility report](https://github.com/CheatoOfficial/PascalVice/issues/new?template=benchmark.md) or link the evidence from a PR. Label third-party figures as such; they don't substitute for a local run.
