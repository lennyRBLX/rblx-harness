# MicroProfiler collection

Load for captures or frame-time claims. Use the [test procedure](procedure.md) for runner readiness/lifecycle. Profiler files never enter the buffer decoder.

## Before execution

For recent CPU frame intervals already held in Studio, call `microprofiler_snapshot` with the selected `studio_id`, `datamodel` (`Edit`, `Client` or `Server`) and up to 32 `frames`. Report the regular and absolute frame IDs. For scope attribution or reproducible frame analysis, save a dump.

For a memory-retention test, collect `studio_stats` on the same running side and at the same workload and cleanup checkpoints in both runs. Save each run’s Stats JSON separately in the project. Call `profile_memory` once with the candidate file in `path` and the baseline file in `baseline_path` to compare matching tags, total MB and instance counts. For memory recorded in a MicroProfiler dump or a Counters CSV, follow the [measurement guide](../../rblx-optimize/references/measurement.md).

When discovering a human-saved dump, record candidates with `harness profile capture baseline --baseline RUN/candidates.json`. Present required settings/focus and profiler enable/pause/save actions together. Choose coverage and spike threshold before execution:

- Sample: declared minimum contiguous frames and actual event coverage.
- Full window: every indexed measurement scope, 1 through expected count.

## Capture handoff

At capture readiness, emit exactly `SIDE|TEST_SCRIPT_NAME|CTRL|PAUSE NOW FOR MICROPROFILER`, outside timing and before encoding or fixture destruction. `continueCapture` may run bounded representative samples while the human pauses; exclude them from completed totals. `context:scope(method, workload, index)` labels run, test, phase and sample index.

`CaptureDone` means the human finished saving, not acceptance. Keep Play available through saving/retrieval; timeout does not authorize Stop while either is pending.

## Retrieve and accept

For an existing project-local dump, call `profile_frames` with its `path`. It accepts viewer-data JSON, supported R0FL HTML dumps, X-Ray HTML dumps and native `.gprx` files. HTML and binary decoding use Node.js. Setup installs the pinned LibMP reader for X-Ray and binary files. Inspect frame intervals, spikes and timer labels. To test a workload, pass its `marker`, the intended `place` ID and `spike_ms`. Use `minimum_frames` for a sample or `expected_frames` for the full numbered sequence. Read the returned `window` for that workload. Preserve the original if the decoder revision is unsupported. [Roblox MicroProfiler](https://create.roblox.com/docs/performance-optimization/microprofiler)

To discover and archive a new supported `microprofile*.html` or `*viewer-data.json` after the human saves it, use `harness profile capture collect --baseline RUN/candidates.json --human-complete --place ID --marker MARKER --coverage sample --min-frames N --spike-ms N --output RUN/captures`. For full coverage use `--coverage full --expected-frames N`. Repeat `--root DIR` on both baseline and collection for custom dump directories.

Match identity, place, markers and coverage; newest-first discovery does not select an ambiguous match. Resolve with `--select FILE`. The collector checks stable writes and retries parsing within bounds. Retain unsupported viewers for native export or an evidenced adapter update; the saved-HTML adapter runs in a separate process.

Compute statistics from one selected event window; do not mix rolling aggregates, exports or captures from different windows. Partial captures support only observed samples, not full-run maxima/averages. Distinguish script duration, scheduling interval, profiler scope and engine frame interval. Frame-time claims require matching profiler evidence. Completed workload with capture pending is not unrun.
