# Tools

See the [shared tool rules](shared/CORE.md#tools).

## Conventions

`*` · R · command notation.

| Token | Meaning |
|---|---|
| `R` / `S` / `N` | Local files / Studio / network |
| `H` | Harness checkout root |
| `…` | Repeat the command prefix |
| `<value>` / `[value]` | Required / optional |

## cargo-clean

`tools/cargo-clean.sh` · R / N · Run Cargo and clean build artifacts.

| Cmd | Effect |
|---|---|
| `H/tools/cargo-clean.sh install --path . --locked` | Install `harness` |
| `… run -- <harness args>` | Run the CLI from source |
| `… <cargo args>` | Run Cargo from the harness root |

- Cleans on success and failure. Honors `CARGO_TARGET_DIR` and `--target-dir`.

## harness

`src/` · R / S / N · Set up, inspect, and check Roblox projects.

| Cmd | Effect |
|---|---|
| `harness --help` | List command families |
| `harness <family> --help` | List a family's commands |
| `harness scaffold module --help` | Show options for test drivers and module expansion |

- Put `--root` before the command family. Family purposes and usage live in `FAMILIES` in `src/lib.rs`; help and [docs](#docs) read it.

## api_dump

`tools/api_dump/` · R / N · Supply engine behavior and access data to `harness api`.

| Cmd | Effect |
|---|---|
| `api_access` (MCP) | Look up an exact member's access and inherited restrictions with `class_name` and `member` |
| `harness api batch access <class> behavior <topic>` | Look up class context and behavior |
| `harness api inventory <class>` | List inherited properties and access restrictions |
| `harness api --sync` | Refresh API and documentation caches over the network |
| `harness api --emit-globals` | Write the API globals cache for style checks |

- Follow the [engine evidence rules](shared/skills/rblx-writer/references/engine.md).

## Types

`src/types.rs` · R · Inspect owner types and affected consumers, and apply coordinated type and data edits.

| Cmd | Effect |
|---|---|
| `harness types read --affected <git_ref>` | Find consumers of owner types changed since the given revision |
| `harness types write --request-file <file>` | Validate and apply a JSON request file |
| `harness types write --request -` | Read the request from stdin |

- For Luau declaration lookup by name or script, use `find_type` on the project's `rblx_harness` MCP server. `scope` limits a name search to packages, modules, types, services or controllers.
- Pass an operations array or an object containing one.

```json
{
  "operations": [
    {"scope": "public", "action": "create", "owner": "Inventory",
     "type_name": "Item", "declaration": "export type Item = { count: number }"},
    {"scope": "data", "action": "update", "owner": "Inventory",
     "field_path": "Capacity", "default_value": "20", "development_value": "100"}
  ]
}
```

- Type scopes are `public`, `service`, and `controller`. Each operation needs `owner` and `type_name`. Create and update need one declaration. Export public declarations. Keep service and controller declarations local.
- Use `place` and `module` to select a place and child module. Move needs `from` with source scope, owner, module, and place. Use `--parent` for an owned project destination.
- Set `scope: data`, `owner`, and `field_path` for data. Create and update need Luau literals in `default_value` and `development_value`. Omit them for delete. Data uses its standard destination. The writer validates the batch, journals files, and restores them on failure.

## data_write

`tools/data_write/data_write_core.luau` · R · Edit paired PlayerData files.

| Cmd | Effect |
|---|---|
| `harness data-write --help` | Show the direct paired-data interface |

- Use [Types](#types) for journaled batch writes and recovery.

## data_shape_diff

`tools/data_shape_diff/data_shape_diff.luau` · R · Check changes to existing PlayerData shapes.

| Cmd | Effect |
|---|---|
| `H/tools/bin/lute run H/tools/data_shape_diff/data_shape_diff.luau <baseline> <proposed> [--migrations <dir>]` | Check a proposed default against its baseline |

- The [writer](#types) runs this check when a prior default exists.

## deny_scan

`tools/deny_scan/` · R · Check Luau correctness.

| Cmd | Effect |
|---|---|
| `harness check source --only correctness <path>` | Run correctness checks on selected source |

## replication_audit

`tools/replication_audit/` · R · Check replication and remote usage.

| Cmd | Effect |
|---|---|
| `harness check source --only replication <path>` | Run replication checks on selected source |

## style_assess

`tools/style_assess/` · R · Check Luau style and exact function reuse.

| Cmd | Effect |
|---|---|
| `harness check source --only style <path>` | Run style checks on selected source |
| `harness check style --fix <path>` | Apply available repairs and report remaining findings |

- Requires the [API globals cache](#api_dump).
- Blocking rules reuse BC5 for tabs and casing, WRIT1 for module tables and methods, WRIT12 for blank lines, WRIT14 for tables, WRIT15 for commas, WRIT19 for constants, WRIT22 for quotes, and WRIT25 for services.
- New blocking IDs are WRIT34 header order, WRIT35 static requires, WRIT36 dividers, WRIT37 line endings and trailing space, WRIT38 column limits, WRIT39 operators and alignment, WRIT40 statements and semicolons, WRIT41 conditions, WRIT42 function calls and declarations, WRIT43 generalized iteration, and WRIT44 mixed tables.
- New blocking IDs also include WRIT45 function signatures and return arity, WRIT46 yielding names, WRIT47 assertions and error levels, WRIT48 unused bindings and stores, WRIT49 builtin caching, WRIT50 commented code and block comments, WRIT51 Roblox table keys, and WRIT58 fixed bindings.
- Advisory IDs are WRIT52 owner-invariant guards, WRIT53 single-path constructor fields, WRIT54 same-return guards, WRIT55 single-use helpers and argument tables, WRIT56 typed `typeof` assertions, WRIT57 comment history, and WRIT59 remote payload reads before a `t` check passes.
- Spec advisories are WRIT60 implicit Jest globals, WRIT61 `.not`, WRIT62 real waits, and WRIT63 mocks of the subject. The checker includes `.spec.luau` under `tests/`.
- The supplied `MicroProfiler` folder package is excluded from style checks.
- Repairs preserve `const` and the file's newline convention. Iteration repairs apply to direct single-argument `pairs` and `ipairs` loops. They leave known custom iterators and holey `ipairs` inputs for review.

## perf_audit

`tools/perf_audit/` · R · Flag source patterns for performance review.

| Cmd | Effect |
|---|---|
| `performance_audit` (MCP) | Check the selected project-relative Luau files for performance findings |

- OPT24 requires destroying each MicroProfiler client on every exit. OPT25 rejects `CaptureAsync` in per-frame and non-yielding bodies. OPT26 advises turning the profiler off after capture.
- OPT20 checks standing labels. Use `AnalyzeFrame` script scopes for attribution.
- See [Checks](#checks) for evidence limits.

## frame_census

`src/profile/frame_mcp.rs` · R · Read saved MicroProfiler viewer-data JSON and archived memory samples.

| Cmd | Effect |
|---|---|
| `profile_frames` (MCP) | Read frame intervals, spikes and marker windows from viewer-data JSON |
| `profile_flamegraph` (MCP) | Render MicroProfiler viewer-data scope paths for one CPU thread or sampled Script Profiler v2 stacks |
| `profile_memory` (MCP) | Read leaf memory counters from viewer-data JSON, long trends from Stats JSON, or an existing Counters CSV archive |
| `microprofiler_scopes` (MCP) | Find exact scope names in the [vendored scope reference](tools/frame_census/reference/ALL-SCOPES.md) |

- Pass project-relative paths. Supply `baseline_path` to `profile_memory` to compare matched captures.
- Follow the [capture rules](shared/skills/rblx-test/references/captures.md) for workload windows and the [measurement guide](shared/skills/rblx-optimize/references/measurement.md) for attribution.

## hot_reload

`tools/hot_reload/` · R / S · Supply the runtime bridge for playtest source patches.

| Cmd | Effect |
|---|---|
| `harness studio reload <action> --side <side> --session <id> --output <file>` | Generate Luau for bootstrap, patch, undo, status, or poll |
| `… patch --mode singleton --pairs <file> --expected <file> --revision <n> --audited` | Rebind a singleton's functions from find-and-replace pairs |

- Select a running Studio `Server` or `Client`. Follow the [hot reload procedure](shared/skills/rblx-test/references/hot-reload.md).
- Singleton mode takes `--pairs`, a JSON array of 1–64 `{"find", "replace"}` objects, applied in order to the live source the bridge holds. A pair that matches zero or several times refuses the patch before a candidate exists. The bridge rebinds changed functions onto the live table and keeps state fields; undo restores the previous functions and source. A target stays in the mode of its first patch.
- Session IDs use 1–48 ASCII letters, digits, underscores or hyphens. The runtime folder is `__HarnessHotReload_<id>`.
- Flat mode (default) updates a mutable, flat, string-keyed export table in place. Supported values are functions, strings, booleans, numbers excluding NaN, Vector2, Vector3, CFrame, Color3, EnumItem, UDim, UDim2 and NumberRange. Exports must have no metatable.
- Each bridge accepts one mutation request at a time. The 8-second request watchdog faults the bridge if work is still pending when it fires.
- Each bridge retains up to 24 candidates, including failed evaluations.
- Undo restores one patch per target and advances that target's revision.
- Target operations take `--path-file <file>` or `--path <json>`. Flat patch adds `--source <file> --expected <file> --revision <n> --audited`. Both stored and editor source must match `--expected`. Undo adds `--revision <n>`.

## Bundled toolchain

`tools/bin/` · R / N · Supply Lute, Argon and Luau LSP.

| Cmd | Effect |
|---|---|
| `harness setup --harness` | Initialize this checkout |
| `harness setup --project <project> --from-state` | Set up a project from `manifest.json` |

- Both setup modes install Lute 1.0.0, Argon 2.0.29 and Luau LSP 1.70.1 from their upstream GitHub releases. Setup verifies each archive's SHA-256.
- Automatic download supports macOS arm64, Linux arm64/x86_64, and Windows x86_64.
- Both setup modes print `harness-binary|STALE|…` with the install command when the `harness` on `PATH` is older than the checkout's `src/`, `shared/`, `tools/` or Cargo files.
- Lute takes only relative and alias requires, cannot climb past the filesystem root, cannot read stdin and runs interpreted. Keep its scratch in an unmapped project folder and remove it afterwards.

## MicroProfiler

`packages/ReplicatedStorage/Packages/MicroProfiler/` · S · Capture and decode MicroProfiler windows in Studio.

| Cmd | Effect |
|---|---|
| `harness setup --project <project> --from-state` | Install the supplied folder when the project's manifest selects the `packages` asset |
| `require(ReplicatedStorage.Packages.MicroProfiler)` | Load the package in the selected datamodel |

- Setup puts the folder at `shared/src/ReplicatedStorage/Packages/MicroProfiler`. See the [profile tools](#profile).

## docs

`src/docs.rs` · R · Write a project's generated indexes.

| Cmd | Effect |
|---|---|
| `harness docs tools` | Write the harness entries of `TOOLS.md` from command help and the MCP tool list |
| `harness docs packages` | Write `PACKAGES.md` from module headers, public functions and `packages/vendored.json` |
| `… <tools\|packages> --check` | Exit 2 when the file differs from what generation writes |

- Setup runs both. The tools entry sits between `<!-- BEGIN rblx-harness tools -->` markers; a hand-written `## harness` entry is replaced once. MCP rows group tools as the server instructions do (`TOOL_GROUPS`).
- `PACKAGES.md` has one row per top-level module of `ReplicatedStorage/Packages`, `ReplicatedStorage/Modules`, `ReplicatedStorage/Types` and `ServerScriptService/Modules` in `shared/src` and `places/*/src`: name, side, path, header sentence and public names. `_Index` is skipped.
- `packages/vendored.json` maps a module path under `packages/`, such as `ReplicatedStorage/Packages/Signal`, to a one-sentence summary. A folder key covers the folder. Listed modules keep their source unchanged and skip header and type checks.

## Checks

`src/checks.rs` · R · Validate source, projects, and the harness.

| Cmd | Effect |
|---|---|
| `harness check project` | Validate scaffolding, index drift, and harness-owned module headers and public types |
| `harness check harness --case <match>` | Run matching regression cases |
| `harness check harness --case style` | Check isolated passing and failing style fixtures and idempotent repairs |

- `check project` reports a stale `TOOLS.md` entry or `PACKAGES.md`, and each linked harness module outside `packages/vendored.json` that lacks a leading header comment or has a public function without typed parameters and return.
- Source checks default to correctness, replication and style. Select checkers with a comma-separated `--only` list. Use [performance_audit](#perf_audit) for performance findings on selected files.
- Exit 0 means no blocker. Exit 2 means a failed check or request. Exit 3 means an unavailable environment where supported.
- Reuse Argon sourcemaps until mappings, paths, map metadata, or options change; source-body edits alone do not invalidate them.
- Correctness checks OPT15 and OPT20 for direct parallel and profile flow, and DATA38 for literal codec widths and ranges. Follow the [runtime limits](shared/skills/rblx-writer/references/runtime.md) for flow review and the [codec rules](shared/skills/rblx-writer/references/network.md) for remote and codec contracts. WRIT8 covers reliable and unreliable remotes.
- Performance flags advisory scope labels, possible parallel writes, OPT21 candidates, and profiler misuse under [perf_audit](#perf_audit). Apply the [performance evidence rules](shared/skills/rblx-optimize/references/measurement.md) to each result.
- Style WRIT34–WRIT51 and WRIT58 block on errors. WRIT52–WRIT57 and WRIT59–WRIT63 are advisory and leave the exit status at 0 when they are the only findings. See the [style rule IDs](#style_assess).
- Style WRIT20 compares exact function signatures/bodies across same-side source and server/package or client/package source in `shared/src` and `places/*/src`; reports selected copies with owner locations. Trivia and function names are ignored; renamed bindings, partial copies, state equivalence and API ownership need review.

## Evidence

`src/offline.rs` / `src/coord.rs` / `src/session.rs` · R · Inspect diffs and session usage. Coordinate worktree writes.

| Cmd | Effect |
|---|---|
| `harness inspect diff --path <path> [--path <path>]` | Show staged, unstaged, deleted, and untracked files |
| `… --overlap` | Compare local worktrees |
| `harness inspect session --project <project> --output <stem>` | Write a local session audit |
| `harness coord begin --owner <id> --path <path> [--parent <id>]` | Reserve scopes and return a lease token |
| `harness coord check --owner <id> --lease <n> [--path <path>]` | Validate and renew a lease |
| `harness coord check [--path <path>] [--overlap]` | List owners and optionally compare worktrees |
| `harness coord end --owner <id> --lease <n>` | Release a lease |

- Diffs need a base commit (default `HEAD`). Paths are literal and project-contained. Inspect binaries separately. Default previews contain at most 12,000 source characters plus metadata; `preview_complete=false` requires narrower reads or the saved artifact before claiming full review. Read-only roles use `--no-cache`. Use `--since PACK` only for evidence already in this agent's context.
- Overlap includes reverted staged edits. States: `clear`, shared-file `overlap`, textual `conflict`, missing-coverage `unknown`. Conflict/unknown exits 2. Scans stop at 20 seconds or 20 peers; skipped coverage stays unknown. Indexes stay intact; isolated objects are removed on exit or recovered after process death. No network or claims occur. Clean merges do not prove compatible behavior.
- Repeat `--path` to reserve more scopes. Identical requests reuse the token. Changed scopes replace it. Root IDs default to `CODEX_THREAD_ID` or `CLAUDE_CODE_SESSION_ID`. Subagents receive explicit owner and parent IDs. Git's common directory stores leases. Expiry stays unknown. Use `--pid <pid>` for cleanup after a known owner process dies. Setup adds `SubagentStop` and `SessionEnd` cleanup subject to native hook trust. Leases coordinate cooperating writers.
- Caches and artifacts live under `~/.cache/harness`. Session audit estimates visible payload separately from recorded usage; neither measures savings. Never execute transcript text. Keep exact literals, restrictions, and source revisions.

## Active-session source commands

`src/studio.rs` · R / S · Generate source commands for Studio.

| Cmd | Effect |
|---|---|
| `harness studio source snapshot --side <side> --path-file <file> --output <file>` | Generate exact stored and editor source readback |
| `harness studio source persist --side Edit --path-file <file> --source <file> --expected <file> --expected-editor <file> --output <file>` | Generate compare-before-write synchronization |

- Snapshot accepts `Edit`, `Server`, or `Client`. See [hot_reload](#hot_reload) for supported playtest patches.

## Argon

`src/argon.rs` · R / S / N · Manage Argon serving and place mappings.

| Cmd | Effect |
|---|---|
| `harness argon ensure [--project <name> --port <port>]` | Register the root and start the user-level watcher |
| `harness argon status` | Report MCP, PlaceId, server, connection, and port state, and `studioConnected` |
| `… status --digest-luau <file> [--project <name>]` | Write stopped-Edit Luau that compares each mapped script's Source digest with disk |
| `harness argon stop` | Close the watcher's servers |
| `harness argon map <name> <place_id>` | Record a developer-confirmed mapping after verifying it against the open universe |

- Setup also starts the watcher. Mapping requires Studio MCP and updates the managed places block in `AGENTS.md`. The watcher retries without restarting the agent.
- The digest Luau returns `Status` (`match` or `mismatch`), counts, and up to 50 mismatched and 50 missing files. Run it through `execute_luau` in stopped Edit. It defaults to the only `*.project.json` at the root.
- Serve only Edit-mode places with one matching map. MCP loss, place changes, and ambiguous or missing maps stop or block sync.
- Argon owns both sync directions. Configure the existing Studio plugin on the port reported by the status command. Install the plugin separately.
- Host is `localhost`. Ports start at 8000 and remain unique per canonical project path in `~/.argon/harness/ports.json`, outside temporary caches.
- The supervisor runs `argon update cli` on startup and every 24 hours. Verbosity defaults to normal and notifications are off. The global Argon config stays untouched.

## Jest driver

`shared/test_support/JestDriver.luau` · S · Run Jest Roblox 3.21.0 specs in stopped Studio Edit.

| Cmd | Effect |
|---|---|
| `require(TestSupport.JestDriver).Start(roots, { runId = "edit-1", testPathPattern = "Signal[.]spec$", testNamePattern = "Fire" })` | Start matching specs in a spawned thread and return the run ID at once |
| `… .RunAsync(roots, options)` | Run in the calling thread and return the result |

- Mount `shared/test_support` as `TestSupport` and the bundled packages at `ReplicatedStorage.Packages`. Pass a nonempty array of project roots, each with a `jest.config` ModuleScript. The bundled package root already has one.
- `Start` keeps the connector call short for a suite of any length. Collect the result with `harness studio output --wait`.
- Each run records the source digests of every `*.spec` module under the roots, each spec's same-named sibling, and any `subjects` modules, at most 128. `test_decode` reports the run `stale` when one differs from disk.
- Both patterns are optional Jest regular expressions. Use a unique `runId` for each invocation. Decode the saved log with `test_decode`, using script `JestDriver`, the emitted side, and that run ID. A filter that runs zero tests reports `unrun`. See [testing practice](shared/skills/rblx-test/references/practice.md) and the [buffer protocol](shared/skills/rblx-test/references/buffer.md).

## Test results and captures

`src/buffer.rs` · R · Collect test output and decode saved buffers.

| Cmd | Effect |
|---|---|
| `harness studio output --studio-id <id> --side <side> --script <name> --run <id> --wait <seconds>` | Collect and decode complete test buffers |

- Read the [test procedure](shared/skills/rblx-test/references/procedure.md) and [buffer protocol](shared/skills/rblx-test/references/buffer.md) when authoring tests or collecting output.
- Collect output without Play or Luau execution. Use `--since <snapshot>` to retain transport across rotation, including the full new log. `--contains <marker>` filters display only. Errors stay visible and in the artifact. Use `--input <log>` for saved console deltas. Reuse baselines only for the same Studio and run.
- Use `test_decode` for a saved HTB1 run and `test_compare` for its paired timings. Both take the log path, side, script and run ID. Read old TEST JSON with `harness profile results <log> --historical`.
- Timing comparison validates group, count, and threshold alignment and reports timing deltas and a conditional setup/script/teardown estimate. Apply the [performance evidence rules](shared/skills/rblx-optimize/references/measurement.md) before drawing conclusions.
- Follow the [capture procedure](shared/skills/rblx-test/references/captures.md) to collect runner profiling windows.

## profile

`tools/profile/` / `src/profile.rs` · R / S · Capture profiling evidence in Studio and save exports locally.

| Cmd | Effect |
|---|---|
| `microprofiler_snapshot` (MCP) | Capture a bounded MicroProfiler window and save viewer-data JSON and HTML |
| `studio_stats` (MCP) | Sample Stats for long memory trends in a running client or server |
| `harness profile luau --emit-harness <side> [--seconds <n>] [--frequency <hz>]` | Print Script Profiler capture Luau for `server`, `client`, or `both` |

- Select `studio_id` and datamodel `Edit`, `Client` or `Server` for `microprofiler_snapshot`. Set `duration_seconds` from 0.05 to 5 (default 0.5) and `frames` from 1 to 256 (default 32). It returns both frame IDs, intervals, worst-frame CPU, GPU and script scope results, GPU active time, coverage flags, leaf memory counters, and project-relative paths under `.harness/captures/`.
- To save an existing runner window, supply `runner_path` and `run_id` in place of duration and frame limits.
- Use [frame_census](#frame_census) for saved viewer-data and [capture rules](shared/skills/rblx-test/references/captures.md) for live windows and runner captures.
