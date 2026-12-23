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

- Commands and `lsp_*` tools take an instance path as a JSON array of names, a `/` path with `%XX` escapes, or a dot path. A dot path names a script only when exactly one script matches and no matched name holds a dot. Container paths (`--parent`, `--driver`) split a dot path at every dot.

## cargo-clean

`tools/cargo-clean.sh` · R / N · Run Cargo and clean build artifacts.

| Cmd | Effect |
|---|---|
| `H/tools/cargo-clean.sh install --path . --locked` | Install `harness` |
| `… run -- <harness args>` | Run the CLI from source |
| `… <cargo args>` | Run Cargo from the harness root |

- Cleans on success and failure. Honors `CARGO_TARGET_DIR` and `--target-dir`.

<!-- BEGIN rblx-harness tools -->
## harness

`src/` · R / S / N · Roblox setup and development.

| Cmd | Effect |
|---|---|
| `harness api --help` | Look up Roblox API access, inventories and engine behavior. |
| `harness types --help` | Apply type and data edits to Studio scripts in one batch. |
| `harness data-write --help` | Edit one paired PlayerData default and development value. |
| `harness check --help` | Check Studio scripts, the project scaffold and index, or the harness itself. |
| `harness docs --help` | Write the harness entries of TOOLS.md. |
| `harness inspect --help` | Show changed files or Studio scripts, compare worktrees and audit session usage. |
| `harness coord --help` | Reserve, renew and release file and Studio write scopes across agents and worktrees. |
| `harness profile --help` | Print Script Profiler capture Luau and read historical test results. |
| `harness studio --help` | Generate Studio source, hot reload and output commands, run test sessions, and boot, map, organize or back up places. |
| `harness packages --help` | Push harness packages into Studio, and record and check the game's Roblox Packages. |
| `harness scaffold --help` | Record new-game answers, install the harness dependency and create test drivers. |
| `harness setup --help` | Install harness rules, indexes and MCP registration into a project or this checkout. |
| `harness hook --help` | Run harness lifecycle hooks for agent hosts. |
| `harness lsp --help` | Run the per-project luau-lsp broker for Studio places and query its tools. |
| `harness mcp --help` | Serve the project tools to agents over stdio. |

- Put `--root <project>` before the family. Help lists each family's commands; the [harness reference](TOOLS.md) holds flags and limits.
- Regenerate this entry with `harness docs tools`.

## rblx_harness MCP

`src/mcp.rs` · R / S · Project tools served to agents.

| Group | Tool | Use |
|---|---|---|
| Find code | `project_inspect` | Use at the start of work in a project, or before adding a service or controller, to learn its places and existing systems. |
| Create code | `write_boilerplate` | Use when a new service, controller, GUI, update, data module, module or script is needed and no existing script should hold it. |
| Check code | `performance_audit` | Use after editing Luau on a hot path, or when reviewing performance, to flag costly source patterns in chosen Studio scripts. |
| Language server | `lsp_diagnostics` | Use after editing a script in Studio, or when a type error is reported, to see type errors and Luau lints for chosen scripts or the whole place. |
| Language server | `lsp_symbols` | Use to find where a function, type or table is declared across a place, to outline one script, or to get its foldable ranges. |
| Language server | `lsp_navigate` | Use before changing a function or type, to follow it: definition, type definition, references, incoming or outgoing calls at a position, or a script's require links. |
| Language server | `lsp_inspect` | Use to read what the type checker knows at a spot: hover types with doc comments, signature help, completions, inlay hints, Color3 values or semantic tokens. |
| Language server | `lsp_edit` | Use to rename a symbol across scripts or to apply a code action, instead of editing each use by hand. |
| Engine facts | `api_access` | Use before calling a Roblox member whose security, context or deprecation you do not know. |
| Test results | `test_decode` | Use after a Studio test run printed its result buffer to a saved log in the project. |
| Test results | `test_compare` | Use when one saved test run timed a baseline and a candidate and you must say which is faster. |
| Test results | `debug_console` | Use when a saved Studio output log holds errors or warnings to trace, such as after a failed playtest. |
| Live profiling | `microprofiler_snapshot` | Use during a running Studio session to capture a frame-time window, or to save a test runner's window. |
| Live profiling | `studio_stats` | Use during a running Studio session to sample memory, instance count and frame counters for trends across checkpoints. |
| Saved profiles | `profile_frames` | Use first on a saved MicroProfiler viewer-data capture, to find frame spikes or measure a marked workload window. |
| Saved profiles | `profile_flamegraph` | Use when a saved capture's time must be seen by call path: which scopes or functions fill a frame. |
| Saved profiles | `script_hotspots` | Use on a saved Script Profiler v2 export when you must name the Luau functions that cost the most CPU. |
| Saved profiles | `profile_memory` | Use when a saved capture must answer how much memory a category holds or how it grew: viewer-data counters, studio_stats JSON or an archived Counters CSV. |
| Saved profiles | `microprofiler_scopes` | Use when a capture shows engine timer labels you cannot explain. |

- Paths are project-relative. Long results page or save under `.harness/reports/`.
- Find shared modules with `lsp_symbols`; `lsp_inspect` hover reads their header comments.
<!-- END rblx-harness tools -->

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
- Access records note that a `NotReplicated` tag is not proof of replication, and carry `house` facts from `tools/api_dump/house_overlay.txt`. Inventory rows carry the `unit` the Creator Docs state, such as `kilobytes per second`.

## Types

`src/types.rs` · R / S · Apply coordinated type and data edits.

| Cmd | Effect |
|---|---|
| `harness types write --request - --studio-id <id>` | Read the JSON request from stdin and write the open Studio place in one batch |
| `harness types write --request-file <file> --studio-id <id>` | Read the request from a project file |

- Find declarations with `lsp_symbols` and consumers of a changed type with `lsp_navigate` references on the project's `rblx_harness` MCP server.
- TYPE1 asks the place's language server for errors in the written scripts after the commit, restores updated scripts in one more batch on an error, and skips when AGENTS.md does not map the place or its server cannot answer.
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
- Use `place` and `module` to select a place and child module. Move needs `from` with source scope, owner, module, and place. Use `--parent` for an owned destination.
- Set `scope: data`, `owner`, and `field_path` for data. Create and update need Luau literals in `default_value` and `development_value`. Omit them for delete. Data uses its standard destination. The writer validates the batch and commits it in one Studio call that checks every script's digest, writes through the script editor and restores every script on any failure. One call is one undo step.

## data_write

`tools/data_write/data_write_core.luau` · R / S · Edit paired PlayerData modules in Studio.

| Cmd | Effect |
|---|---|
| `harness data-write <Key.Path> --default <literal> --dev <literal> --studio-id <id>` | Stage `Default`, `Development` and `Typed` under `ServerScriptService.Services.PlayerData` and commit one batch |

- Lute receives the module texts over loopback; nothing is written to disk. Use [Types](#types) to batch data with type edits.

## data_shape_diff

`tools/data_shape_diff/data_shape_diff.luau` · R · Check changes to existing PlayerData shapes.

| Cmd | Effect |
|---|---|
| `harness data-write … --studio-id <id>` | Check a proposed default against the current one |

- `data-write` and the [type writer](#types) run this check over loopback when a prior default exists.

## deny_scan

`tools/deny_scan/` · R · Check Luau correctness.

| Cmd | Effect |
|---|---|
| `harness check studio --studio-id <id> --only correctness --path <instance path>` | Run correctness checks on Studio scripts |

- WRIT64 flags rethrown `debug.traceback` results. WRIT65 flags logging whole tables or Instances. BC8 flags `tick()`.
- BC9 advises calling `Humanoid:Move` from `PreSimulation` when it finds `:Move` in `Heartbeat`, `Stepped` or `PostSimulation`.
- BC10 blocks `C0`, `C1`, `Part0` and `Part1` writes on known `AnimationConstraint` receivers. It advises using `BindToSimulation` for Animator-driven `Transform` writes in render callbacks, `PreAnimation`, `PostSimulation` or `Heartbeat`.
- BC11 flags impulses and `AssemblyLinearVelocity` writes after parenting the same identifier in the same block without yielding. Wait one frame.

## replication_audit

`tools/replication_audit/` · R · Check replication and remote usage.

| Cmd | Effect |
|---|---|
| `harness check studio --studio-id <id> --only replication --path <instance path>` | Run replication checks on Studio scripts |

## style_assess

`tools/style_assess/` · R · Check Luau style and exact function reuse.

| Cmd | Effect |
|---|---|
| `harness check studio --studio-id <id> --only style --path <instance path>` | Run style checks on Studio scripts |
| `harness check style --fix <path>` | Apply available repairs to harness `packages/` source files and report remaining findings |

- Requires the [API globals cache](#api_dump).
- Blocking rules reuse BC5 for tabs and casing, WRIT1 for module tables and methods, WRIT12 for blank lines, WRIT14 for tables, WRIT15 for commas, WRIT19 for constants, WRIT22 for quotes, and WRIT25 for services.
- New blocking IDs are WRIT34 header order, WRIT35 static requires, WRIT36 dividers, WRIT37 line endings and trailing space, WRIT38 column limits, WRIT39 operators and alignment, WRIT40 statements and semicolons, WRIT41 conditions, WRIT42 function calls and declarations, WRIT43 generalized iteration, and WRIT44 mixed tables.
- New blocking IDs also include WRIT45 function signatures and return arity, WRIT46 yielding names, WRIT47 assertions and error levels, WRIT48 unused bindings and stores, WRIT49 builtin caching, WRIT50 commented code and block comments, WRIT51 Roblox table keys, and WRIT58 fixed bindings.
- Advisory IDs are WRIT52 owner-invariant guards, WRIT53 single-path constructor fields, WRIT54 same-return guards, WRIT55 single-use helpers and argument tables, WRIT56 typed `typeof` assertions, WRIT57 comment history, and WRIT59 remote payload reads before a `t` check passes.
- Spec advisories are WRIT60 implicit Jest globals, WRIT61 `.not`, WRIT62 real waits, and WRIT63 mocks of the subject. They apply to `*.spec` modules.
- The supplied `MicroProfiler` folder package is excluded from style checks.
- Repairs preserve `const` and the file's newline convention. Iteration repairs apply to direct single-argument `pairs` and `ipairs` loops. They leave known custom iterators and holey `ipairs` inputs for review.

## perf_audit

`tools/perf_audit/` · R · Flag source patterns for performance review.

| Cmd | Effect |
|---|---|
| `harness check studio --studio-id <id> --only performance --path <instance path>` | Check Studio scripts for performance findings |
| `performance_audit` (MCP) | Check up to 32 Studio scripts by instance path |

- OPT24 requires destroying each MicroProfiler client on every exit. OPT25 rejects `CaptureAsync` in per-frame and non-yielding bodies. OPT26 advises turning the profiler off after capture.
- OPT27 flags logging, string formatting and JSON encoding in per-frame callbacks.
- OPT28 flags per-frame `TimePosition` writes and `:AdjustSpeed` calls. Each affected track adds about 2–4 KB/s of upload. Seek only tracks that carry weight.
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
- A file that is not complete JSON reports `invalid profile JSON` with the line and column before any schema error.
- Follow the [capture rules](shared/skills/rblx-test/references/captures.md) for workload windows and the [measurement guide](shared/skills/rblx-optimize/references/measurement.md) for attribution.

## hot_reload

`tools/hot_reload/` · R / S · Supply the runtime bridge for playtest source patches and live calls.

| Cmd | Effect |
|---|---|
| `harness studio reload <action> --side <side> --session <id>` | Print Luau for bootstrap, patch, undo, status, or poll |
| `… patch --mode singleton --pairs <json\|-> --expected-digest <digest> --revision <n> --audited` | Rebind a singleton's functions from find-and-replace pairs |
| `… invoke --path <json> --method\|--function <name> [--args <json\|->] [--wait <seconds>]` | Call a function on the live module and return its values |
| `… result --request <id> [--wait <seconds>]` | Collect a call that was still running |

- Select a running Studio `Server` or `Client`. Follow the [hot reload procedure](shared/skills/rblx-test/references/hot-reload.md).
- Singleton mode takes `--pairs`, a JSON array of 1–64 `{"find", "replace"}` objects, applied in order to the live source the bridge holds. A pair that matches zero or several times refuses the patch before a candidate exists. The bridge rebinds changed functions onto the live table and keeps state fields; undo restores the previous functions and source. A target stays in the mode of its first patch.
- Session IDs use 1–48 ASCII letters, digits, underscores or hyphens. The runtime folder is `__HarnessHotReload_<id>`.
- Flat mode (default) updates a mutable, flat, string-keyed export table in place. Supported values are functions, strings, booleans, numbers excluding NaN, Vector2, Vector3, CFrame, Color3, EnumItem, UDim, UDim2 and NumberRange. Exports must have no metatable.
- Each bridge accepts one mutation request at a time. The 8-second request watchdog faults the bridge if work is still pending when it fires.
- Each bridge retains up to 24 candidates, including failed evaluations.
- Undo restores one patch per target and advances that target's revision.
- Invoke reaches the live module, which a connector `require` does not. `--method` calls `module:name(...)` and `--function` calls `module.name(...)` with the `--args` JSON array, in its own thread. It waits up to `--wait` seconds (0–30, default 5) and returns `RequestId`, `Status` (`Running`, `Returned` or `Failed`), `Count` and `Values` keyed `"1"`, `"2"`… Instances return their full name and class; tables stop at depth 4 and 64 entries. The bridge keeps the last 24 calls and refuses calls while a patch is pending or after a fault.
- Target operations take `--path <json>`, a JSON array of instance names. Flat patch adds `--source <text|-> --expected-digest <digest> --revision <n> --audited`. The stored source must have `--expected-digest` and the editor source must equal it. Undo adds `--revision <n>`.
- Text inputs are inline values or `-` for stdin; one input per command may read stdin. Generated Luau goes to stdout for `execute_luau`. No script source is read from or written to disk.

## Bundled toolchain

`tools/bin/` / `tools/luau-lsp/` · R / N · Supply Lute and the custom luau-lsp.

| Cmd | Effect |
|---|---|
| `harness setup --harness` | Initialize this checkout |
| `harness setup --project <project> --from-state` | Set up a project from `manifest.json` |

- Both setup modes install Lute 1.0.0 from its upstream GitHub release and verify the archive's SHA-256. Automatic download supports macOS arm64, Linux arm64/x86_64, and Windows x86_64.
- luau-lsp is the [Studio build](#luau-lsp-studio-build) tracked in `tools/luau-lsp/` with `SHA256SUMS`; nothing downloads it. Only macOS arm64 is supplied.
- Both setup modes keep the user-level Serena MCP server off in the project: `deniedMcpServers` in `.claude/settings.json` and `enabled = false` under `[mcp_servers.serena]` in `.codex/config.toml`. Each run restores both.
- Both setup modes print `harness-binary|STALE|…` with the install command when the `harness` on `PATH` is older than the checkout's `src/`, `shared/`, `tools/` or Cargo files.
- `harness --version` prints the version, the commit the binary was built from (`+dirty` when its sources differed) and the build time.
- Lute takes only relative and alias requires, cannot climb past the filesystem root, cannot read stdin and runs interpreted. Harness rules receive script text from the harness over loopback; never give Lute a script file.

## luau-lsp Studio build

`tools/luau-lsp/` · R / S · Luau LSP 1.70.1 with a per-place Studio plugin listener, and its companion plugin.

| Cmd | Effect |
|---|---|
| `H/tools/luau-lsp/luau-lsp lsp --studio-place-id <PlaceId>` | Serve LSP on stdio and accept the plugin on port `20000 + PlaceId % 12768` |
| `… lsp --studio-port <port>` | Accept the plugin on an explicit port |
| `LUAU_LSP_STUDIO_PLACE_ID=<PlaceId>` | Set the PlaceId for editors that cannot pass arguments |

- `harness hook session-start` installs both files. It runs from Claude Code's `SessionStart` hook, when the `rblx_harness` MCP server starts and once during `harness setup --project`, only in projects with `.roblox` and `manifest.json`.
- It blocks when a harness copy differs from `tools/luau-lsp/SHA256SUMS`. Otherwise it hash-compares and atomically replaces `~/.local/bin/luau-lsp` (mode 755; a differing old file stays as `luau-lsp.replaced-<sha8>`) and the plugin in `~/Documents/Roblox/Plugins` or `%LOCALAPPDATA%\Roblox\Plugins`. It warns when `luau-lsp` on `PATH` resolves elsewhere and asks for a Studio restart after a plugin install while Studio runs. Harness commands always run `~/.local/bin/luau-lsp`.
- Lines read `luau-lsp|OK|sha256:<8>`, `companion|INSTALLED|sha256:<8>` and `lsp:<Place>|PENDING|127.0.0.1:<port>|…`. Blockers are recorded under `~/.cache/harness/lsp/`, and the `lsp_*` tools, `studio_stats` and `microprofiler_snapshot` refuse until a later check passes. `install.lock` there serializes sessions.
- After changing either file, regenerate the sums from `tools/luau-lsp`: `shasum -a 256 luau-lsp LuauLSPCompanion.rbxmx > SHA256SUMS`.
- After a Studio restart the plugin starts automatically, derives the port from `game.PlaceId`, retries every 2 seconds until a server with the same PlaceId answers, resends the DataModel after a server restart and follows PlaceId changes. Unpublished places use PlaceId 0.
- The server serves one Studio session at a time. Other sessions get 409 until the owner clears, unloads or misses heartbeats for 10 seconds.
- Endpoints: `GET /info`, `GET /get-file-paths`, `POST /full`, `POST /clear`, on `127.0.0.1` and `[::1]`. The server refuses a port another process already answers on.

## lsp broker

`src/lsp.rs` · R / S · Run one luau-lsp per place and answer the `lsp_*` tools.

| Cmd | Effect |
|---|---|
| `harness lsp serve [--idle-seconds <n>]` | Start the project broker; session start and the MCP server start it |
| `harness lsp status` | Report each place's port, plugin state and open documents |
| `harness lsp stop` | Stop the broker and its servers |
| `harness lsp query <diagnostics\|symbols\|navigate\|inspect\|edit> [--args <json>]` | Run one `lsp_*` tool from the shell |

- One server runs per AGENTS.md `## places` entry, on port `20000 + PlaceId % 12768`. Sessions share the broker through a socket under `~/.cache/harness/lsp/` that carries no text. It exits 600 seconds after its last client unless `--idle-seconds` says otherwise.
- The workspace is an empty temp directory. The broker opens every script at a virtual path from text read into memory, and before each request one `execute_luau` call returns the scripts that changed in Studio since the last sync. Human edits and `multi_edit` calls both show up.
- `place-not-connected` names the port when no open Studio has the place; `ambiguous-studio` when several do. Sibling scripts with one name are `ambiguous` and stay closed. Scripts under an instance with `HarnessBackup=true` stay closed.
- While any Studio with the place is in Play, the broker and `check project` answer from the last Edit snapshot and label the result `play-mode-stale`. A place never synced in Edit answers `play-mode`, and `lsp_edit` apply is refused until the playtest stops.
- With a baseline held under the session key, `lsp_diagnostics` marks each row `new` and counts `new_errors` and `baseline`; `new_only` returns new rows and fails only on new errors.
- `lsp_edit` with `apply` and the type writer commit through the batch writer.
- Workspace symbols list the scripts whose name contains the query, with line counts, before the server's declarations.

## MicroProfiler

`packages/ReplicatedStorage/Packages/MicroProfiler/` · S · Capture and decode MicroProfiler windows in Studio.

| Cmd | Effect |
|---|---|
| `harness studio organize --place <Name> --studio-id <id>` | Push the folder when the project's manifest selects the `packages` asset |
| `harness packages push MicroProfiler --studio-id <id>` | Push it on its own |
| `require(ReplicatedStorage.Packages.MicroProfiler)` | Load the package in the selected datamodel |

- It lands at `ReplicatedStorage.Packages.MicroProfiler`. See the [profile tools](#profile).

## docs

`src/docs.rs` · R · Write a project's generated tool index.

| Cmd | Effect |
|---|---|
| `harness docs tools` | Write the harness entries of `TOOLS.md` from command help and the MCP tool list |
| `… tools --check` | Exit 2 when the file differs from what generation writes |

- Setup runs it. The generator replaces the managed harness tools block or an existing `## harness` entry. MCP rows follow the server's `TOOL_GROUPS`, and each MCP instruction group names its `TOOL_GROUPS` tools in order.
- `harness mcp --list` prints the server's instructions and every tool with its input and output schemas as JSON.
- No module index is generated: `lsp_symbols` finds shared modules and `lsp_inspect` hover reads their header comments.
- `packages/vendored.json` maps a module path under `packages/`, such as `ReplicatedStorage/Packages/Signal`, to a one-sentence summary. A folder key covers the folder. Listed modules keep their source unchanged and skip header and type checks.

## Checks

`src/checks.rs` · R / S · Validate Studio scripts, projects and the harness.

| Cmd | Effect |
|---|---|
| `harness check project` | Validate scaffolding, index drift, and harness-owned module headers and public types |
| `harness check studio --studio-id <id> --path <instance path>` | Check Studio scripts: language-server diagnostics plus rule findings |
| `… --new-only` / `… --summary` | Show only findings the session added / per-script counts |
| `harness check studio --changed` | Check the script a `multi_edit` hook event names |
| `harness check studio --studio-id <id> --invariants <json\|->` | Check run mode, `Enabled` values, descendant counts and absent leftovers without reading scripts |
| `harness check harness --case <match>` | Run matching regression cases |
| `harness check harness --case style` | Check isolated passing and failing style fixtures and idempotent repairs |

- `check project` reports a stale `TOOLS.md` entry, relative Markdown links whose file or heading is absent (outside dot folders and the harness checkout), and each linked harness module outside `packages/vendored.json` that lacks a leading header comment (WRIT66) or has a public function without typed parameters and return (WRIT67). WRIT68 notes `any` in a public function's types and is advisory. The `modules` family in `tools/module_audit/` checks these over a `SourceSet`.
- `check project` and the git pre-commit hook that setup installs (`harness hook pre-commit`; an existing hook moves to `pre-commit.local` and runs first) reject `*.lua`, `*.luau`, `*.rbxm(x)`, `*.rbxl(x)` and JSON instance maps outside `rblx-harness` and dot folders.
- Studio writes (script batches, organize, package and model pushes, persist, backups, session flags, `lsp_edit` apply) refuse a Studio whose list entry has `file` set or is not saved to Roblox: `local-place`, `unsaved-place`, or `unknown-studio` when the target is not listed.
- `check studio` runs its rules inside the language-server broker, which reads the place through its digest cache and fetches only scripts whose text changed; only findings return. An unmapped place or an unreachable broker falls back to a full read. It asks its language server for the named scripts' diagnostics (the broker syncs them first), and runs correctness, replication and style (with WRIT20 over the whole place) on them, plus WRIT66 and WRIT67 on harness-owned modules. Setup installs a Claude Code `PostToolUse` hook on `mcp__Roblox_Studio__multi_edit` that runs `--changed`; it always exits 0, returns new findings as context within 40 lines and 6,000 characters, and blocks on new errors. It also blocks when a `replace_all` edit's `old_string` is still in the script's stored source or editor draft, naming the script, the string and both counts.
- `check studio` also runs its rules and diagnostics on the session baseline's text (key: the hook event's `session_id`, then `CODEX_THREAD_ID` or `CLAUDE_CODE_SESSION_ID`). A finding is `new: false` when the same rule or diagnostic code fired on the same whitespace-normalized line of the same script at the baseline. Only new errors set `blocked`; `baseline` counts the old errors and findings. Without a held baseline every finding is new.
- Status `missing` (a named script was not found, is ambiguous or sits under a `HarnessBackup=true` subtree) and `unrun` (the language server did not answer, or the place is unmapped) exit 2, as does `blocked`.
- `--invariants` takes a JSON object with any of `mode` (the Studio list mode), `enabled` (path to expected boolean), `counts` (`path`, optional `class`, and `equals`, `min` or `max` over descendants) and `absent` (paths). It prints one row per invariant with `pass` and exits 2 when any fails.
- Claude Code hooks run `harness --root "${CLAUDE_PROJECT_DIR}" …`. Without `--root` the harness uses the nearest folder above the working directory that holds both AGENTS.md and manifest.json. The `--changed` hook blocks when that AGENTS.md has no `## places` block.
- Setup installs the spill guard, `harness hook spill-guard`. Before an unranged Studio MCP `script_read` of a script over 300 lines it refuses the read. After `script_read`, `execute_luau` and `script_grep` it deletes the spill files those tools saved and asks for ranged reads. It reads only a line count from Studio.
- `check studio` defaults to correctness, replication and style. Select families with a comma-separated `--only` list of `correctness`, `replication`, `style`, `performance` and `modules`.
- Exit 0 means no blocker. Exit 2 means a failed check or request. Exit 3 means an unavailable environment where supported.
- Correctness checks OPT15 and OPT20 for direct parallel and profile flow, and DATA38 for literal codec widths and ranges. Follow the [runtime limits](shared/skills/rblx-writer/references/runtime.md) for flow review and the [codec rules](shared/skills/rblx-writer/references/network.md) for remote and codec contracts. WRIT8 covers reliable and unreliable remotes.
- Performance flags advisory scope labels, possible parallel writes, OPT21 candidates, and profiler misuse under [perf_audit](#perf_audit). Apply the [performance evidence rules](shared/skills/rblx-optimize/references/measurement.md) to each result.
- Style WRIT34–WRIT51 and WRIT58 block on errors. WRIT48 keeps its unused-binding half: Luau's `LocalUnused`, `FunctionUnused` and `ImportUnused` lints do not report unused parameters or loop variables. WRIT52–WRIT57 and WRIT59–WRIT63 are advisory and leave the exit status at 0 when they are the only findings. See the [style rule IDs](#style_assess).
- Style WRIT20 compares exact function signatures/bodies across same-side scripts and server/package or client/package scripts in the place, outside `HarnessBackup=true` subtrees; reports selected copies with owner locations. Trivia and function names are ignored; renamed bindings, partial copies, state equivalence and API ownership need review.
- `checks::check_source_set` runs the same families over an in-memory Studio `SourceSet`: `tools/rule_host.luau` fetches the texts from a 127.0.0.1 loopback host under a per-run token and posts findings back, keyed by instance path. Rule scope needles are instance-path fragments; `ClassName=Script` matches a Script whose RunContext is not Client.

## Evidence

`src/offline.rs` / `src/coord.rs` / `src/session.rs` · R / S · Inspect diffs and session usage. Coordinate worktree and Studio writes.

| Cmd | Effect |
|---|---|
| `harness inspect diff --path <path> [--path <path>]` | Show staged, unstaged, deleted, and untracked files |
| `… --overlap` | Compare local worktrees |
| `harness inspect diff --left <x> --right <y> [--tokens]` | Compare two project files or Git blobs (`<rev>:<path>`) by lines or Luau tokens |
| `harness inspect diff --studio [--place <name>] [--key <owner>]` | Compare a place's scripts with the baseline taken at session start or `coord begin` |
| `harness inspect session --project <project> --output <stem>` | Write a local session audit |
| `harness coord begin --owner <id> --path <path> [--parent <id>]` | Reserve scopes and return a lease token |
| `… --place-id <id> --instance <path>` | Reserve instance-path scopes in a Studio place |
| `harness coord check --owner <id> --lease <n> [--path <path>]` | Validate and renew a lease |
| `harness coord check [--path <path>] [--overlap]` | List owners and optionally compare worktrees |
| `harness coord end --owner <id> --lease <n>` | Release a lease |
| `harness coord begin --owner <id> --drive [--parent <id>]` | Reserve the Studio drive lease `studio:#drive` |

- A pair diff returns hunks with line numbers, or with `--tokens` the changed tokens and their `line:column` on each side; layout, whitespace and comments do not count, so `equal` shows a format-only change. It prints to stdout and caches nothing.
- Diffs need a base commit (default `HEAD`). Paths are literal and project-contained. Inspect binaries separately. Default previews contain at most 12,000 source characters plus metadata; `preview_complete=false` requires narrower reads or the saved artifact before claiming full review. Read-only roles use `--no-cache`. Use `--since PACK` only for evidence already in this agent's context.
- Overlap includes reverted staged edits. States: `clear`, shared-file `overlap`, textual `conflict`, missing-coverage `unknown`. Conflict/unknown exits 2. Scans stop at 20 seconds or 20 peers; skipped coverage stays unknown. Indexes stay intact; isolated objects are removed on exit or recovered after process death. No network or claims occur. Clean merges do not prove compatible behavior.
- Repeat `--path` to reserve more scopes. Identical requests reuse the token. Changed scopes replace it. Root IDs default to `CODEX_THREAD_ID` or `CLAUDE_CODE_SESSION_ID`. Subagents receive explicit owner and parent IDs. Git's common directory stores leases. Expiry stays unknown. Use `--pid <pid>` for cleanup after a known owner process dies. Setup adds `SubagentStop` and `SessionEnd` cleanup subject to native hook trust. Leases coordinate cooperating writers.
- One agent drives Studio at a time: play, keyboard and mouse input, character navigation and opening or closing places. Setup installs a Claude Code `PreToolUse` hook (`harness hook drive`) on those Studio MCP tools that takes or renews `studio:#drive` for 10 minutes per call and refuses the call while another agent holds it. Stopping play shortens the lease to a minute; session or subagent end releases it.
- Studio scopes are stored as `studio:<PlaceId>/<instance path>` and conflict across every worktree, because the place is shared. `--instance` takes an instance path; a dot path must resolve through the broker to one script or folder in the open place, or `coord begin` exits 2 with state `refused`. `coord begin` with Studio scopes asks the language-server broker to hold that place's baseline under the owner.
- Studio baselines live only in the broker's memory: the MCP server takes one per session (key `CODEX_THREAD_ID` or `CLAUDE_CODE_SESSION_ID`) at start. A place that is not open waits, and its first sync fills the baseline. `inspect diff --studio` returns added, removed and changed scripts by instance path with one hunk each, prints to stdout and caches nothing.
- No command writes script text read from Studio to the project, `~/.cache/harness` or `TMPDIR`; the sentinel case in `check harness` runs every Studio-reading command and tool against a fake Studio to hold this. Caches and artifacts live under `~/.cache/harness`. Session audit estimates visible payload separately from recorded usage; neither measures savings. Never execute transcript text. Keep exact literals, restrictions, and source revisions.

## Active-session source commands

`src/studio.rs` · R / S · Read source digests and persist accepted source in Studio.

| Cmd | Effect |
|---|---|
| `harness studio source snapshot --side <side> --path <json>` | Print Luau that returns stored and editor source digests |
| `harness studio source persist --studio-id <id> --path <json> --expected-digest <digest> <--source <text\|-> \| --pairs <json\|->>` | Write accepted source in one batch-writer commit |

- Snapshot accepts `Edit`, `Server`, or `Client` and returns `StoredDigest`, `EditorDigest` and `DraftMatches`, never source text. Digests use the `fnv1a32:<hex>:<length>` form.
- Persist runs in stopped Edit as one `apply_batch` commit that refuses unless the stored source still has `--expected-digest` and has no differing editor draft. `--pairs` applies the playtest's find-and-replace pairs to the current Studio source first. It prints the committed digest and, under `checks`, the `check studio --changed` result for the written script. The commit stands whatever the checks find. Exit 2 means refused, 3 means Studio is unavailable.
- Use persist for scripts whose names hold dots, such as LIVE tests.
- See [hot_reload](#hot_reload) for supported playtest patches.
- `harness studio boot [--place <name>]` takes its type verdict from the place's language server (`diagnostics`: errors outside `_Index`, `Packages`, `Modules` and `Tests`), then playtests. A place AGENTS.md does not map, or a server that cannot answer, exits 3.
- `harness studio census --studio-id <id>` scans the place's own scripts, read into memory, for `:Destroy()` and `:Clone()` on large models.

## Test sessions

`src/studio_session.rs` · R / S · Run multi-client playtests and address test processes and windows.

| Cmd | Effect |
|---|---|
| `harness studio session start --studio-id <edit id> --clients <n> --enable <LIVE name>` | Enable one LIVE pair, start the test and wait for every player |
| `harness studio session keepalive --studio-id <edit id> [--for <s>]` | Poke each client and the server every 10–15 s until the session ends |
| `harness studio session end --studio-id <edit id>` | End the test and restore the recorded Enabled flags |
| `harness studio wait --studio-id <id> --path <path> --attribute <name> --timeout <s>` | Wait until the attribute is set |
| `harness studio sessions [--end <editpid>]` | List Studio processes by pid and role; stop one Edit's test processes |
| `harness studio window --pid <pid> --expect-title <title> --size <W>x<H>` | Resize a Studio window whose title matches (macOS) |

- A LIVE pair is one server Script and at most one client script that share the name `LIVE.<Name>`. `start` enables that pair, disables every other enabled LIVE script, and records the flags in `.harness/sessions/<studio id>.json`. A second pair or a running session is refused.
- The test starts with `ExecuteMultiplayerTestAsync` in a spawned thread, with `SkipReview=true` added to `--args`. A start with no full player count after `--timeout` (90 s) or a busy launch is hung: the harness ends that Edit's test processes, waits `--settle` (20 s) and relaunches once. `--edit-pid` names Edit when the process list cannot.
- `end` calls `EndTest` in a spawned thread on the test server. `wait` reads the test server when the id has a running session; `--side` picks `Server`, `Client` or `Edit`. It reports `done`, `unrun` on timeout, or `missing` when the path never resolved; both failures exit 2.
- `sessions --end` refuses a pid that is not an Edit process and never stops Edit. `window` refuses a pid that is not Studio and a title that does not match exactly; two clients share a title, so address them by pid.
- Commands that take `--studio-id` also take `--place <Name>`: the one open Edit Studio holding that AGENTS.md place supplies the id.

## Studio copies, models and attributes

`src/studio_tree.rs` · R / S · Back up and restore instances in place, carry models and prune attributes.

| Cmd | Effect |
|---|---|
| `harness studio backup <path>... --label <text> --studio-id <id>` | Clone instances into `ServerStorage/HarnessBackups/<label>` |
| `harness studio checkpoint save --label <text> --path <path> --studio-id <id>` | Save a checkpoint; the same storage as `backup` |
| `harness studio checkpoint compare\|restore --label <text> --studio-id <id>` | Compare live scripts with a checkpoint by digest, or write its scripts back in one batch |
| `harness studio models pull <path> --out <file.rbxm> --studio-id <id>` | Save a script-free instance as `.rbxm` in a dot folder |
| `harness studio models push <file.rbxm> --parent <path> [--replace] --studio-id <id>` | Insert a script-free `.rbxm` in stopped Edit |
| `harness studio attributes audit --path <path>... --studio-id <id>` | Count attribute names under roots and say which ones scripts mention |
| `harness studio attributes remove --unread --path <path>... [--keep <name>] --studio-id <id>` | Remove names no script mentions through the batch writer |

- The label folder carries `HarnessBackup=true` and each copy `HarnessSource=<path>`. Labels are 1–64 letters, digits, `-`, `_` or `.`; an existing label is refused. Backups stay in the place until you delete them.
- `restore` writes changed scripts and recreates deleted ones in one batch-writer commit; scripts added since the checkpoint stay and are listed. Script text stays in memory.
- Models move as base64 pages under 100,000 characters and through the package transfer. A model holding any script is refused in both directions. Model files live in a dot folder such as `.harness/models/`.
- An attribute counts as read when a script quotes its name. `Harness*` and `RBX*` names are kept. `remove` refuses while a script calls `GetAttributes()` unless `--allow-dynamic`; `--dry-run` prints the plan. Backup subtrees are skipped.

## Package transfer

`src/transfer.rs` · R / S · Carry a harness package into stopped Studio Edit.

| Cmd | Effect |
|---|---|
| `harness packages list` | Print each package name, source path and default parent |
| `harness packages push <name\|--all> --studio-id <id> [--parent <path>] [--replace]` | Build an in-memory `.rbxm`, send it, check digests and parent it |
| `… [<name>] --git <rev>:<dir> --parent <path>` | Push a folder or script as committed at `<rev>` in the project's Git repository |

- Units are the children of `packages/<Service>/<Container>/`, files directly under a service, and `TestSupport` from `shared/test_support` (default parent `ReplicatedStorage`). Pass a bare name or a path such as `ReplicatedStorage/Packages/MicroProfiler` when names repeat.
- A folder becomes a `Folder`, or a script when it holds `init.luau`, `init.server.luau` or `init.client.luau`. `X.luau` is a `ModuleScript`, `X.server.luau` a `Script` and `X.client.luau` a `LocalScript`. A vendored package's tree descriptor may only point `tree.$path` at a subfolder. `*.model.json` carries `className`, `name` and `children` only. Other files are skipped.
- The root carries `HarnessPackage` and `HarnessRevision` (harness commit, `+dirty` when package sources differ); each script carries `HarnessDigest`.
- Base64 chunks of at most 4 MiB go into `shared.__HarnessTransfer[<id>]`. The commit call decodes, deserializes, refuses any digest mismatch, missing or extra script, creates missing parent Folders below the service, parents the package and clears the slot. An existing target needs `--replace`, which swaps it inside the same call as one undoable change.
- `--parent` takes an instance path and is refused with `--all`. Output is `packages-push|PUSHED|…` or `packages-push|FAILED|…` per package; any failure exits 2. A commit whose reply is lost has an unknown outcome: inspect the target before retrying.
- `--git` names the path from the repository root, as `git show` does, and needs `--parent`. The name defaults to the last path component. Regular files are extracted to a temporary folder that is removed after the push; `HarnessRevision` is `git:<commit>`.
- Nothing else is written to disk, nothing is read back except counts and paths, and nothing is uploaded.

## Studio organize

`src/organize.rs` · R / S · Map places and build each one from `manifest.json`.

| Cmd | Effect |
|---|---|
| `harness scaffold project emit` | Write only `manifest.json` and the guidance files for a new project |
| `harness studio map <Name> [--studio-id <id>]` | Record the open Studio's PlaceId under `<Name>` in the AGENTS.md `## places` block |
| `harness studio organize --place <Name> [--studio-id <id>]` | Probe, commit missing folders, entry scripts, frames and attributes once, then push selected assets |
| `harness check project [--studio-id <id>]` | Check the manifest, session-start record, file guard and each open mapped place's tree |

- The Studio must hold a cloud-saved place whose PlaceId matches the AGENTS.md `## places` entry. Local `.rbxl` files, playtests and other places are refused before any write.
- Shared folders get `HarnessManaged=true`; place folders also get `HarnessPlace=<Name>`. Present instances keep their text; reruns commit and push nothing.
- Emit refuses a folder that already holds Luau, model or place files.
- The batch writer creates Folders (empty text) and sets attributes in the same commit and rollback as script writes.

## Roblox Packages

`src/packages.rs` · R / S · Record and check the game's shared Roblox Packages.

| Cmd | Effect |
|---|---|
| `harness packages record --place <Name> [--studio-id <id>] [--replace-id]` | Store each package root's `PackageId`, `VersionNumber` and content digest in `manifest.json` `packages` |
| `harness packages status [--place <Name> \| --all] [--studio-id <id>]` | Compare each open mapped place's package roots with the manifest |

- Roots P1–P8 are `ReplicatedStorage.{Packages,Modules,Types}`, `ServerScriptService.{Services,Modules,Server}` and `StarterPlayer.StarterPlayerScripts.{Controllers,Client}`. Manifest keys are dotted root paths; values are `{id, version, digest}`. Other manifest content is kept.
- The digest is the `fnv1a32` source digest of the sorted `<instance path>\t<script digest>\n` lines of the root's scripts. One read-only probe per place; no script text leaves Studio.
- States: `missing` (root absent or no `PackageLink`), `foreign` (`PackageId` differs from the record or is unrecorded), `behind` / `ahead` (`VersionNumber` lower / higher than recorded), `changed` (same version, different digest: unpublished edits), `place-code-in-package` (a descendant with `HarnessPlace`, a `PlaceServices`, `PlaceControllers` or `PlaceChildren` instance, or a place-scoped manifest service or controller directly under P4 or P6), `current`. Unmapped places print `UNMAPPED`; places not open print `NOT-CHECKED`.
- Each non-current root prints `packages-step|…` with the Studio step only the developer can take: Convert to Package, insert from the Toolbox, enable AutoUpdate, Update All, Publish to Package. Run `record` after each Convert or Publish. It refuses roots that are behind, changed or foreign (`--replace-id` accepts a new `PackageId`).
- `check project` errors on `missing`, `behind`, `foreign` and `place-code-in-package` in each open mapped place, and notes `changed` and `ahead`. Without recorded packages it only notes the conversion step.
- The harness never publishes package versions, never writes `AutoUpdate` or `Status` and never moves a `PackageLink`.

## Jest driver

`shared/test_support/JestDriver.luau` · S · Run Jest Roblox 3.21.0 specs in stopped Studio Edit.

| Cmd | Effect |
|---|---|
| `require(TestSupport.JestDriver).Start(roots, { runId = "edit-1", testPathPattern = "Signal[.]spec$", testNamePattern = "Fire" })` | Start matching specs in a spawned thread and return the run ID at once |
| `… .RunAsync(roots, options)` | Run in the calling thread and return the result |

- Push `TestSupport` with `harness packages push TestSupport --studio-id <id>` and the bundled packages to `ReplicatedStorage.Packages`. Pass a nonempty array of project roots, each with a `jest.config` ModuleScript. The bundled package root already has one.
- `Start` keeps the connector call short for a suite of any length. Collect the result with `harness studio output --wait`.
- Each run records the source digests of every `*.spec` module under the roots, each spec's same-named sibling, and any `subjects` modules, at most 128. `test_decode` reports the run `stale` when one differs from the scripts in the Studio named by `studio_id`. A `harness studio output` decode checks against its `--studio-id` Studio.
- Both patterns are optional Jest regular expressions. Use a unique `runId` for each invocation. Decode the saved log with `test_decode`, using script `JestDriver`, the emitted side, and that run ID. A filter that runs zero tests reports `unrun`. See [testing practice](shared/skills/rblx-test/references/practice.md) and the [buffer protocol](shared/skills/rblx-test/references/buffer.md).

## TestSupport helpers

`shared/test_support/` · S · Drive and measure tests in Studio.

| Cmd | Effect |
|---|---|
| `harness scaffold module --test LIVE.<Name> --place <Place> --studio-id <id>` | Create a LIVE server Script and client LocalScript of that name, one under each Tests folder, and print their digests |
| `Runner.RunAsync(driver, spec)` | Run one spec; `spec.subjects` lists modules whose digests the run records |
| `PeerTiming.new()` · `Stamp` · `Observe` · `Summary` | Time events between server and clients on the server clock; `Publish` and `Watch` carry stamps in attributes |
| `RemoteCensus.new([limit])` · `Record` · `Report` | Count sends, peak, mean and p95 bytes per remote; flag unreliable sends over `limit` (default 900 B) |

- The LIVE halves pass `check studio` and run only in a Studio playtest after `RunId` is set on them.
- A Runner run records the driver's and each subject's source digest. `test_decode` reports the run `stale` when one differs from Studio. A copy whose source reads empty is not recorded.
- `Runner.run` remains an alias of `RunAsync`.
- PeerTiming and RemoteCensus `Check(…, context, …)` turn their results into Runner checks.

## Test results and captures

`src/buffer.rs` · R · Collect test output and decode saved buffers.

| Cmd | Effect |
|---|---|
| `harness studio output --studio-id <id> --side <side> --script <name> --run <id> --wait <seconds>` | Collect and decode complete test buffers |
| `harness studio artifact --studio-id <id> --driver <path> --run <id> --out <file>` | Collect a TestSupport artifact to a file |

- Read the [test procedure](shared/skills/rblx-test/references/procedure.md) and [buffer protocol](shared/skills/rblx-test/references/buffer.md) when authoring tests or collecting output.
- Collect output without Play or Luau execution. Use `--since <snapshot>` to retain transport across rotation, including the full new log. `--contains <marker>` filters display only. Errors stay visible and in the artifact. Use `--input <log>` for saved console deltas. Reuse baselines only for the same Studio and run.
- Stopped Edit is not a server, so the Jest driver prints CLIENT records there. A side mismatch or missing output names the side to collect.
- Use `test_decode` for a saved buffer run and `test_compare` for its paired timings. Both take the log path, side, script and run ID. Read old TEST JSON with `harness profile results <log> --historical`.
- Artifacts take an instance path for `--driver` and unique run IDs. The collector defaults to Edit or the running Server. Pass `--side Client` for client artifacts. It collects up to 16 MiB in 32 KiB pages.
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
