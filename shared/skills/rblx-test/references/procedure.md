# Test execution

Use `rblx-test` for selection/output rules and CORE for evidence reuse. Freeze source during comparisons; preserve prior revisions after repairs.

## Prepare

- Keep drivers under `tests/<Place>/<side>/`, Argon-mapped to ServerScriptService.Tests or StarterPlayerScripts.Tests. Stage a disabled driver with `harness scaffold module --test <Mode>.<Name> --place <Place> --side server|client`. Mount `shared/test_support` beside each authored side. Keep fixture ownership with the test and preserve unrelated tests.
- For syntax or type errors in a Luau driver, call `type_check` with the driver's path in `paths` and the test place's mapping in `project`.
- Prepare persistent Studio source and new test drivers/invocation in stopped Edit. Before restarting an authorized active session for supported iteration, use [hot reload](hot-reload.md). Its temporary bridge and candidates may run during Play. Apply permanent source writes in Edit. Use Roblox Studio MCP `start_stop_play` for authorized Play/Stop. Keep Computer Use and screenshots out of this procedure.
- Save run ID, source hashes, build, caller, Workspace/Studio settings, focus, seed and options once in run artifacts; mark unknowns.
- Present outstanding human settings/actions together. Wait for confirmed readiness before dependent setup/warm-up/measurement. Set driver `RunId` and `Ready` before Play when ready. For profiler work, first read [captures.md](captures.md).

## Runner and measurements

`Runner.run(driver, spec)`: readiness → warm-up → measurement → optional capture-waiting → collection → completion. `State`, `WorkloadState`, `ProfilerState` and `CollectionState` are independent attributes. `Cancel` ends work; bound readiness, execution, capture continuation and collection deadlines. Callbacks must yield within their bound; Luau cannot preempt non-yielding callbacks. Split long benchmark runs into complete cases within the connector's deadline. After a timeout, check the existing run state before retrying.

Own instances, connections, tasks and restoration callbacks through context; release once in reverse order on all exits. Restore properties only while they retain this run's assigned value; failed preflight permits no restoration writes.

Automate fixtures, workload, warm-up and collection. Reset warm-up counters. `context:metric` declares method/workload/kind; `context:measure` times a callback; `observe` adds duration. Exclude logging, encoding, transport, setup and teardown from workload timing; report affected setup/teardown separately. Use non-yielding regions for CPU claims.

Predeclare positive spike thresholds. Averages include spikes: combine totals/counts, not unweighted means. Retain observation indices/durations for at most 256 spikes per metric plus overflow count; scheduling samples are not engine frame indices. Do not print normal frames.

## Collect and finish

For a live console inspection, call Roblox Studio MCP `get_console_output` with the selected `studio_id`. When a run needs to wait for all chunks or retain output across log rotation, use `harness studio output --studio-id ID --side CLIENT|SERVER --script NAME --run RUN --wait SECONDS`. Save its artifact and use `--since ARTIFACT` to resume the same run.

For a saved run, give `test_decode` the project-relative raw log `path`, `side` (`CLIENT` or `SERVER`), `script` and `run`. If the source is a collector artifact, save its retained `transport` entries one per line in the project first. For paired timings, call `test_compare` with the same inputs and the recorded `baseline` and `candidate` method names. For errors and stack frames, give `debug_console` the original project-local console log. Continue from `next_line` as needed.

Set `Collected` only after complete decoded results and required evidence retrieval. Archive accepted source, raw transport and captures before deleting temporary files or redundant originals. Keep useful tests, active Studio logs and the sole copy of unresolved evidence; remove owned temporary drivers/resources. Report check states and outstanding human actions accurately.
