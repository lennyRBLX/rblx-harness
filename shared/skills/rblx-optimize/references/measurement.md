# Performance evidence

## Choose the evidence

Use the project's `rblx_harness` MCP tools. Pass project-relative paths for saved artifacts.

- **Luau CPU.** Call `script_hotspots` on a Script Profiler v2 JSON export. Self time belongs to the function and inclusive time includes its callees. To trace a sampled stack, call `profile_flamegraph` with `format="script"`. Map a reported script and line to its function with `lsp_symbols` kind `document`, and read it with `read_script`. For capture code, use `harness profile luau --emit-harness client`, selecting `server` or `both` for those workloads. [Roblox Script Profiler](https://create.roblox.com/docs/studio/optimization/scriptprofiler)
- **Frame time.** Use `microprofiler_snapshot` for a live window and `profile_frames` for intervals, spikes and marker coverage in saved viewer-data JSON. [Capture procedure](../../rblx-test/references/captures.md)
- **Memory.** Use `profile_memory` on a capture's viewer-data JSON for per-category leaf counters in that window. It also reads existing Counters CSV archives. Use `studio_stats` for long trends in total memory and instance counts. Save its result as JSON for `profile_memory`.
- **Memory comparison.** Supply a candidate `path` and a `baseline_path` from the same source. Deltas use the last available reading for each metric, which may precede the endpoint. Missing observations have null deltas.
- **Instrumentation.** Use the [workload timer](../../rblx-test/references/procedure.md#runner-and-measurements) for paired cases and the [elapsed-time clock](../../rblx-writer/references/luau.md) for one block. Client Render Stats provide draw-call and triangle counts.

## Find frame-time issues

- Analyze spikes and steady cost separately within one capture window. Use frames with full event coverage for attribution. Flag partial frames and frames with unmatched or open scopes.
- Inspect the worst frames' CPU, GPU and script scopes from `AnalyzeFrame`. Look up observed engine labels with `microprofiler_scopes`, by exact label or by search text.
- Inclusive and multi-thread totals measure work volume. Use `profile_flamegraph` with `format="microprofiler"` and `thread` to check a scope's share of one CPU thread's frame time. Width represents completed scope durations. Stop at the first dominant cause.
- Read the `physics` block of `profile_frames` or `microprofiler_snapshot` before blaming the engine for a slow physics step. It keeps engine time and script time apart.
- Read the `fast_clusters` block of the same tools for avatar and skinned mesh spikes. Start at `verdict`, and follow [Diagnose a capture](fast-clusters.md#diagnose-a-capture).
- Judge GPU load by GPU active time. Keep CPU and GPU timelines separate and use GPU frame bounds as timing context.

## Find memory issues

- Read leaf counters by category. Parent counters include their children. Keep startup separate from steady state and peak memory separate from retained memory.
- Attribute retention when growth survives cleanup across several steady samples.

## Resolve

- Reduce work or frequency first, then batch engine calls or use a cheaper equivalent API. Tune Luau last. Use the [engine cost](engine-costs.md) and [Luau cost](luau-costs.md) references to choose a change.
- Re-measure and count gains that exceed [baseline variation](#benchmarks). Recheck peak frames and retention. Stop when the workload meets its budget.
- Gate each change on the measure its cause moves; report other causes without gating on them. Save a restore point after each kept change, so a failed later change reverts alone.
- Put a candidate the user may remove behind one switch the test sets. Keep a list of every edit site to delete or make unconditional.
- Report before and after values with units, regular and absolute frame IDs, window and side. Label estimates.

## Cost comparisons

- Record location, consumer, size and key distribution, hit rate, update rate, precision and lifetime. Name missing inputs and the smallest decisive comparison before changing a representation flagged by a source audit.
- Assign build/load/runtime/save/transfer phase, frequency and reuse. Charge hashing, key creation, extraction and codecs only where performed. Never charge runtime decompression for data not decoded there.
- Compare lifetime cost (setup + frequency × operation cost) and amortization against separate CPU, latency, retained/peak memory and byte budgets. Extra CPU can be acceptable for material memory/transfer/storage savings within latency.
- For frame hot spots, estimate operations per frame from update cadence and fanout, including bursts. Label extrapolated costs and use them to choose what to measure against the shared `1,000 / target FPS` millisecond frame budget.
- Match production representations, access, seeds, distributions, updates, semantics, precision and environment. Measure affected construction, update, lookup, extraction and sorting. Include conversion in lifetime costs.
- Require equivalent results or verified error bounds. Measure affected throughput, latency, allocations/GC, retained/peak memory and encoded/transmitted bytes. Include original strings, dictionaries, indexes, metadata, copies, decoded tables and scratch. Report buffer length as bytes of data. Measure heap use separately.
- For OPT21 source findings, check aliases, helper effects, cardinality, frequency and phase before attributing a cost.

## Benchmarks

- Make one change per test, then choose the next; skip candidate matrices. A new probe or sampler is a change: run it on unchanged code first, then add the change with the probe still on. One candidate against an interleaved control is one test.
- Use target-workload measurements to resolve uncertain tradeoffs or quantify a gain. Treat timings from another device, scene, or execution mode as evidence for choosing what to test.
- Warm each case and keep an observable result from the timed work. Match the scene, app focus, frame cap and compiler settings other than the setting under test. Record device, frame phase, optimization level, observed frame rate and workload alongside the runner's standard run metadata. Put `--!optimize 2` at the top of a timed script and of the modules it times, because Studio compiles at level 1, and time client code without `--!native`, because Studio runs it and most clients do not. Use the [deployment execution tier](luau-costs.md) for target claims. Keep Edit-mode results scoped to that environment and measure rendered work on a representative playtest client.
- For setter-only tests, precompute poses and vary values across frames to exercise real changes. Also measure the full workload, including downstream rendering, physics or replication costs.
- Repeat matched trials. For frame comparisons, interleave no-op, baseline and candidate windows inside one session with matched starting state, and vary case order when it could bias the result. Across sessions in one day, one timing check on the same scripts failed 6% to 92% of the time. (Studio 0.751, 2026-12) Set every pass mark from a no-change control's own spread and treat deltas inside it as inconclusive; `test_compare` reports that spread. Treat a measure whose behavior shifts mid-run as telemetry. Confirm a result that varies between runs with several from-source runs. Recheck decision-critical results when runtime, hardware, scene or workload changes.

## Network

- Measure latency in-band: stamp the server time when state is captured into the packet, compute the delay when the client applies it, and report mean, p95 and peak per loss setting. Apply the [timing rules](../../rblx-test/references/practice.md#timing).
- Stamp motion timing with simulated time: the sum of PostSimulation step times. Client marks sampled in PostSimulation are physics steps, not drawn frames; record the observed render rate.
- Report payload bytes (`buffer.len`) apart from wire bytes. Take wire bytes from each receiver's `Stats.DataReceiveKbps` or MicroProfiler network data, over the same window. In a local test the server's `DataSendKbps` counts one client. (Studio 0.751, 2026-12)
- Measure each message at its worst case. When a test sends it too rarely to show its size range, sample the encoder over the run or scale the fixture.

## Collect and report

- Execute through [rblx-test](../../rblx-test/SKILL.md). For paired HTB1 timings, name alternatives as methods and phases or operations as workloads. Call `test_compare` with the saved log path, side, script, run ID and the baseline and candidate method names. Interpret crossover with production reuse and comparable batch sizes.
- Report what changed and its behavior tradeoffs. Give before and after measurements with units and sample variation when available. Label estimates and unmeasured costs explicitly. Provide evidence for each claimed improvement.
