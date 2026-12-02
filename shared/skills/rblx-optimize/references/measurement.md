# Performance evidence

## Choose the evidence

Use the project's `rblx_harness` MCP tools. Pass project-relative paths for saved artifacts.

- **Luau CPU.** Call `script_hotspots` on a Script Profiler v2 JSON export. Self time belongs to the function and inclusive time includes its callees. To trace a sampled stack, call `profile_flamegraph` with `format="script"`. Map a reported script and line to its source with `find_function`. For capture code, use `harness profile luau --emit-harness client`, selecting `server` or `both` for those workloads. [Roblox Script Profiler](https://create.roblox.com/docs/studio/optimization/scriptprofiler)
- **Frame time.** For recent CPU frame intervals in Studio, call `microprofiler_snapshot` on the selected Studio and datamodel. For a saved MicroProfiler dump, call `profile_frames` to inspect spikes and verify marker coverage. Look up observed timer names with `microprofiler_scopes`. To see where scope time went, call `profile_flamegraph` with `format="microprofiler"`. It selects the non-GPU thread with the most measured scope time. Supply `thread` to inspect a specific CPU thread. Width is elapsed time in complete scopes on that thread. Use the reported partial counts when interpreting coverage. [Capture procedure](../../rblx-test/references/captures.md)
- **Memory.** Call `studio_stats` on the selected running client or server. Save its returned capture as JSON and use `profile_memory` for total MB, tag changes and instance counts. The same tool reads available memory counters in a MicroProfiler dump, or ranks `/memory/` counters in a Counters CSV snapshot. Check the returned units and available tags. Parent counters can include their children. [Roblox Stats](https://create.roblox.com/docs/reference/engine/classes/Stats) · [Counters mode](https://create.roblox.com/docs/performance-optimization/microprofiler/modes#counters-mode)
- **Memory comparison.** Give `profile_memory` a candidate `path` and a `baseline_path` from the same source, place and Studio side where recorded. Each delta uses the last available reading for that metric, which can precede the capture endpoint. Missing observations have null deltas. Review categories by signed growth and compare steady workloads across several captures before attributing retention.
- **Instrumentation.** When engine labels leave attribution open, add a [named scope](../../rblx-writer/references/runtime.md) around the suspected work. Use the [workload timer](../../rblx-test/references/procedure.md#runner-and-measurements) for paired cases or the [elapsed-time clock](../../rblx-writer/references/luau.md) for one block. Client Render Stats provide draw-call and triangle counts.

## Cost comparisons

- Record location, consumer, size and key distribution, hit rate, update rate, precision and lifetime. Name missing inputs and the smallest decisive comparison before changing a representation flagged by a source audit.
- Assign build/load/runtime/save/transfer phase, frequency and reuse. Charge hashing, key creation, extraction and codecs only where performed. Never charge runtime decompression for data not decoded there.
- Compare lifetime cost (setup + frequency × operation cost) and amortization against separate CPU, latency, retained/peak memory and byte budgets. Extra CPU can be acceptable for material memory/transfer/storage savings within latency.
- For frame hot spots, estimate operations per frame from update cadence and fanout, including bursts. Label extrapolated costs and use them to choose what to measure against the shared `1,000 / target FPS` millisecond frame budget.
- Match production representations, access, seeds, distributions, updates, semantics, precision and environment. Change one mechanism per pair. Measure affected construction, update, lookup, extraction and sorting. Include conversion in lifetime costs.
- Require equivalent results or verified error bounds. Measure affected throughput, latency, allocations/GC, retained/peak memory and encoded/transmitted bytes. Include original strings, dictionaries, indexes, metadata, copies, decoded tables and scratch. Report buffer length as bytes of data. Measure heap use separately.
- For OPT21 source findings, check aliases, helper effects, cardinality, frequency and phase before attributing a cost.

## Benchmarks

- Use target-workload measurements to resolve uncertain tradeoffs or quantify a gain. Treat timings from another device, scene, or execution mode as evidence for choosing what to test.
- Warm each case and keep an observable result from the timed work. Match the scene, app focus, frame cap and compiler settings other than the setting under test. Record device, frame phase, optimization level, observed frame rate and workload alongside the runner's standard run metadata. Use the [deployment execution tier](luau-costs.md) for target claims. Keep Edit-mode results scoped to that environment and measure rendered work on a representative playtest client.
- For setter-only tests, precompute poses and vary values across frames to exercise real changes. Also measure the full workload, including downstream rendering, physics or replication costs.
- Repeat matched trials. For frame comparisons, interleave no-op, baseline and candidate windows with matched starting state, and vary case order when it could bias the result. Treat deltas within baseline variation as inconclusive. Recheck decision-critical results when runtime, hardware, scene or workload changes.

## Collect and report

- Execute through [rblx-test](../../rblx-test/SKILL.md). For paired HTB1 timings, name alternatives as methods and phases or operations as workloads. Call `test_compare` with the saved log path, side, script, run ID and the baseline and candidate method names. Interpret crossover with production reuse and comparable batch sizes.
- Report what changed and its behavior tradeoffs. Give before and after measurements with units and sample variation when available. Label estimates and unmeasured costs explicitly. Provide evidence for each claimed improvement.
