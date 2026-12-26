# MicroProfiler capture

## Prepare

- Name the workload, Studio side and budgets. The frame budget is `1,000 / target FPS` milliseconds. Include memory and byte limits. Wrap suspect Luau work in stable [profiler scopes](../../rblx-writer/references/runtime.md): a bound render step shows in a capture only through a scope inside it. Expect CPU scopes on part of the frames, such as 40 to 100 of about 250. (Studio 0.751, 2026-12)
- Match side, place, workload, setup, window and checkpoints across comparisons. Cover long windows with repeated captures at matched checkpoints.
- Choose a spike threshold and coverage target before running. For a sample, require a minimum contiguous window and check actual event coverage. For a full window, require every indexed scope in sequence.

## Capture and save

- Capture on the selected Studio datamodel while the workload runs. For an independent window, call [`microprofiler_snapshot`](../../../../TOOLS.md#profile) with `studio_id` and `datamodel` (`Edit`, `Client` or `Server`).
- Run one profiler at a time. Call `CaptureAsync` from a thread that may yield (OPT25), with up to 256 frames. Read counters from the same result because each capture resets frame limits and counter history. Turn the profiler off and destroy the client on every exit (OPT24, OPT26).
- Set `spec.capture = { seconds = 0.5, frames = 32 }` in the [test runner](procedure.md#runner-and-measurements) to capture during the workload. Use `context:scope(method, workload, index)` to label the run, test, phase and sample index.
- Retrieve the runner window when `ProfilerState` is `available`, before stopping the playtest. Call `microprofiler_snapshot` with `studio_id`, `datamodel`, the exact driver `runner_path` from the DataModel (for example `["ServerScriptService", "Tests", "Measure.Shop"]`), and `run_id`. Leave the window limits unset.
- Save viewer-data JSON for tools and HTML for people. `microprofiler_snapshot` returns a summary of the worst frames with full CPU event coverage and warns when too few qualify; the `report.json` it saves beside the viewer data holds every frame. Reuse saved captures whenever they cover the question. Profiler artifacts use their own collection path independent of the test buffer.

## Inspect

- Call `profile_frames` with the viewer-data `path`. For a workload window, supply `marker`, `place` and `spike_ms`. Use `minimum_frames` for a sample or `expected_frames` for the full numbered sequence. Check the returned `window`.
- Keep script duration, scheduling interval and engine frame interval distinct. Base each frame-time claim on the matching capture window. Partial captures describe observed samples only.
- Follow the [measurement rules](../../rblx-optimize/references/measurement.md) for CPU and GPU scope attribution, memory and comparisons.
