# Test execution

Use `rblx-test` for selection/output rules and CORE for evidence reuse. Freeze source during comparisons; preserve prior revisions after repairs.

## Prepare

- Keep drivers in Studio under `ServerScriptService.Tests` or `StarterPlayer.StarterPlayerScripts.Tests`. Stage a disabled driver with `harness scaffold module --test <Mode>.<Name> --place <Place> --side server|client --studio-id <id>`; it pushes `TestSupport` beside the driver when absent. Push it yourself with `harness packages push TestSupport --studio-id <id>`. Keep fixture ownership with the test and preserve unrelated tests.
- For syntax or type errors in a Luau driver, call `lsp_diagnostics` with the driver's instance path in `paths` and the test place in `place`.
- Follow [hot reload](hot-reload.md) for authorized active-session iteration and use stopped Edit for permanent writes and setup of new drivers and invocations. Use Roblox Studio MCP `start_stop_play` for authorized Play/Stop. Keep Computer Use and screenshots out of this procedure.
- Save run ID, source hashes, build, caller, Workspace/Studio settings, focus, seed and options once in run artifacts; mark unknowns.
- Keep each connector call under 40 seconds; a call near 70 seconds drops the connector for minutes. Start long runs, including split benchmark cases, in a spawned thread and finish them through their collector.
- Run server-only checks with no player through `StudioTestService:ExecuteRunModeAsync` from Edit, and end them with `EndTest` from the server. An open test blocks new runs: read what it holds, then end it with `EndTest` from its own server.
- Present outstanding human settings/actions together. Wait for confirmed readiness before dependent setup/warm-up/measurement. Set driver `RunId` and `Ready` before Play when ready. For profiler work, first read [captures.md](captures.md).

## Runner and measurements

`Runner.run(driver, spec)` advances through readiness, warm-up, measurement and collection. An optional [MicroProfiler window](captures.md) runs with the workload. `State`, `WorkloadState`, `ProfilerState` and `CollectionState` are independent attributes. `Cancel` ends work. Bound readiness, execution and collection deadlines. Callbacks must yield within their bound since Luau cannot preempt them. After a timeout, check the existing run state before retrying.

Own instances, connections, tasks and restoration callbacks through context; release once in reverse order on all exits. Restore properties only while they retain this run's assigned value; failed preflight permits no restoration writes.

Automate fixtures, workload, warm-up and collection. Reset warm-up counters. `context:metric` declares method/workload/kind; `context:measure` times a callback; `observe` adds duration. Exclude encoding, transport, setup and teardown from workload timing; report affected setup/teardown separately. Use non-yielding regions for CPU claims.

Predeclare positive spike thresholds. Averages include spikes: combine totals/counts, not unweighted means. Retain observation indices/durations for at most 256 spikes per metric plus overflow count; scheduling samples are not engine frame indices.

## Collect and finish

Send full results through the [buffer protocol](buffer.md). Return ad hoc results as compact summaries, since connector Luau has no HTTP and Studio cannot write files. For a live console inspection, call Roblox Studio MCP `get_console_output` with the selected `studio_id`. When a run needs to wait for all chunks or retain output across log rotation, use `harness studio output --studio-id ID --side CLIENT|SERVER --script NAME --run RUN --wait SECONDS`. Save its artifact and use `--since ARTIFACT` to resume the same run.

For a saved run, give `test_decode` the project-relative raw log `path`, `side` (`CLIENT` or `SERVER`), `script`, `run` and the `studio_id` whose scripts decide freshness. If the source is a collector artifact, save its retained `transport` entries one per line in the project first. For paired timings, call `test_compare` with the same inputs and the recorded `baseline` and `candidate` method names. For errors and stack frames, give `debug_console` the original project-local console log. Continue from `next_line` as needed.

Set `Collected` only after complete decoded results and required evidence retrieval. Archive raw transport and captures before deleting temporary files or redundant originals. Keep useful tests, active Studio logs and the sole copy of unresolved evidence; remove owned temporary drivers/resources. Report check states and outstanding human actions accurately.
