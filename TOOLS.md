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

- Commands, `lsp_*` tools, `read_script` and `edit_script` take an instance path as a JSON array of names, a `/` path with `%XX` escapes, or a dot path. A dot path names a script only when exactly one script matches and no matched name holds a dot. Container paths (`--parent`, `--driver`) split a dot path at every dot.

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
| `harness profile --help` | Print Script Profiler capture Luau. |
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
| Find code | `search_scripts` | Use to find text in the scripts of a Studio place, such as every use of a remote, tag or attribute name, instead of a Luau search or Studio's script_grep. |
| Read and edit scripts | `read_script` | Use to read a Studio script by instance path, whole, by line range or by plain-text search, including names that hold a dot such as LIVE.Combat. |
| Read and edit scripts | `edit_script` | Use to edit one existing Studio script with find-and-replace pairs, including names that hold a dot such as LIVE.Combat. |
| Create code | `write_boilerplate` | Use when a new service, controller, GUI, update, data module, module or script is needed and no existing script should hold it. |
| Language server | `lsp_diagnostics` | Use after editing a script in Studio, or when a type error is reported, to see type errors and Luau lints for chosen scripts or the whole place. |
| Language server | `lsp_symbols` | Use to find where a function, type or table is declared across a place, to outline one script, or to get its foldable ranges. |
| Language server | `lsp_navigate` | Use before changing a function or type, to follow it: definition, type definition, references, incoming or outgoing calls of a symbol given by name or position, or a script's require links. |
| Language server | `lsp_inspect` | Use to read what the type checker knows at a name or position: hover types with doc comments, signature help, completions, inlay hints, Color3 values or semantic tokens. |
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

- Paths are project-relative. Long results page.
- Find shared modules with `lsp_symbols`; `lsp_inspect` hover reads their header comments.
<!-- END rblx-harness tools -->

## api_dump

`tools/api_dump/` · R / N · Supply engine access, docs and behavior to `harness api`.

| Cmd | Effect |
|---|---|
| `api_access` (MCP) | Look up members of one class by `class_name` with `member` or `members`; `context` adds the class and full records |
| `harness api access <Class\|Class.Member> [--json]` | Look up one member, or a class with its ancestors |
| `harness api inventory <Class> [--json]` | List declared and inherited properties with their restrictions |
| `harness api behavior <topic\|Class.Member> [--json]` | Read reviewed engine-behavior records |
| `harness api batch <access\|inventory\|behavior> <query>... [--json]` | Run several of these lookups in one reply |
| `harness api doc <Class.Member\|Class\|page[#heading]>...` | Print the docs text of named members, classes or pages |
| `harness api docs <text>` | Search the Creator Docs text; each hit names its page, line and heading or member |
| `harness api find <word>...` | List classes, members, enums and enum items by name, with kind and tags |
| `harness api enum <Enum>` | List an enum's items |
| `harness api class <Class> [--all]` | List a class's own members with signatures and summaries |
| `harness api --sync` | Refresh API and documentation caches over the network |
| `harness api --emit-globals` | Write the API globals cache for style checks |
| `harness api --check-overlay` | List house notes whose class or member left the dump |

- Follow the [engine evidence rules](shared/skills/rblx-writer/references/engine.md).
- `--help` after a verb prints its usage and row format. Exit 2 means nothing matched or bad arguments; exit 3 means the local cache is missing.
- Rows are `|`-separated text with the fact first and `void` for an empty cell. The last row is the source: sync date, freshness and revisions. `--json` prints the records; a batch shares repeated evidence through `$ref`.
- `access` and `batch` take `Class`, `Class.Member`, `Class:Member` or `Class Member`. A member's JSON records match `api_access`.
- `api_access` returns one short row per member, up to 32, then the source.
- `doc` covers classes, datatypes, libraries, enums and globals, and finds inherited members. A page over 20 KB lists its members or headings with their lines.
- `docs` prints at most 20 passages, 3 a page. When no passage holds every word, it keeps the ones with the rarest words and says what the first lacks. `find` prints at most 200 names.
- A `behavior` miss lists the topics and the closest docs passages.
- `freshness` is `stale` when the installed Studio's release, such as `0.751`, differs from the synced one. The dump names no release, so the synced docs' `STUDIO_VERSION` stands for both. Where either release is unknown, as on Windows, a sync older than 7 days is stale.
- Access records note that a `NotReplicated` tag is not proof of replication, and carry `house` facts from `tools/api_dump/house_overlay.txt`. Rows carry the `unit` the Creator Docs state, such as `kilobytes per second`.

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
- Set `scope: data`, `owner`, and `field_path` for data. Create and update need Luau literals in `default_value` and `development_value`. Omit them for delete. Data goes to the same module as [data-write](#data_write). The writer validates the batch and commits it in one Studio call that checks every script's digest, writes through the script editor and restores every script on any failure. One call is one undo step.

## data_write

`tools/data_write/data_write_core.luau` · R / S · Edit paired PlayerData modules in Studio.

| Cmd | Effect |
|---|---|
| `harness data-write <Key.Path> --default <literal> --dev <literal> --studio-id <id>` | Stage `Default`, `Development` and `Typed` under the project's PlayerData module and commit one batch |

- `player_data` in `manifest.json` names the module by instance path, such as `ServerStorage/Game/PlayerData`. Without it the module is `ServerScriptService/Services/PlayerData`. A missing module is refused by path.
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
| `microprofiler_scopes` (MCP) | Explain exact scope labels, or find scopes by text, in the [vendored scope reference](tools/frame_census/reference/ALL-SCOPES.md) |

- Pass project-relative paths. Supply `baseline_path` to `profile_memory` to compare matched captures.
- `profile_frames` returns a `physics` block with engine, script and total step time per frame, or names the scope the capture lacks.
- `microprofiler_scopes` takes `scopes`, up to 32 exact labels, `query`, words to find in scope names and explanations, or both. Exact labels come first in `matches`, then names, then explanations. A page holds `limit` matches (1 to 32, default 10); pass `next_match` as `start_match` for the next one.
- A file that is not complete JSON reports `invalid profile JSON` with the line and column before any schema error.
- Follow the [capture rules](shared/skills/rblx-test/references/captures.md) for workload windows and the [measurement guide](shared/skills/rblx-optimize/references/measurement.md) for attribution.

## hot_reload

`tools/hot_reload/` / `src/studio/reload.rs` · R / S · Patch, call, probe and watch live modules in a playtest through a runtime bridge.

| Cmd | Effect |
|---|---|
| `harness studio reload bootstrap --side <side> --session <id> [--wait <seconds>] [--studio-id <id>…]` | Create the bridge and wait until it is `Ready` |
| `… status [--path <json>]` | Report the bridge, or one patch target |
| `… patch --path <json> --source <text\|-> --expected-digest <digest> --revision <n> --audited [--wait <seconds>]` | Replace a flat export table |
| `… patch --mode singleton --pairs <json\|->` | Rebind a singleton's functions from find-and-replace pairs |
| `… undo --path <json> --revision <n> [--wait <seconds>]` | Undo a target's last patch |
| `… invoke --path <json> --method\|--function <name> [--args <json\|->] [--wait <seconds>]` | Call a function on the live module and return its values |
| `… invoke --request <id> [--wait <seconds>]` | Collect a call that was still running |
| `… run --file <path>… [--config <json\|->] [--wait <seconds>]` | Run the agent's own Luau files in the bridge's VM |
| `… gui [--filter <text>] [--offset <n>] [--limit <n>]` | List the client's clickable GUI objects and where to click them |
| `… watch --path <json> [--signal <name>…] [--property <name>…] [--attribute <name>…]` | Record signals and changes of an instance |
| `… watch [--since <n>] [--limit <n>] [--stop]` | Read the record, and with `--stop` disconnect first |

- Select a running Studio `Server` or `Client`. Follow the [hot reload procedure](shared/skills/rblx-test/references/hot-reload.md).
- With `--studio-id`, the action runs in that window and prints the decoded reply. Repeat it for several windows; they run at once and print an array with each `studio_id`. `--place <Name>` picks the one window that plays the place. Without either, the action prints its Luau for `execute_luau`.
- Exit 2 means a refusal (`Status` `Refused` with the cause), or a patch, undo or call that ended `Failed` or `TimedOut`. Exit 3 means `Unavailable`: Studio did not answer, and the call may still have run. A reply over 100,000 characters is refused.
- `status` without `--path` returns the session, side, last request, `Pending`, `Faulted`, each target's mode, revision and `CanUndo`, `RunningCalls` and the candidate count. While the bridge boots it returns `Status` `Booting`.
- `patch` and `undo` wait up to `--wait` seconds (0–30, default 10) and return `RequestId`, `Status` (`Applied`, `Failed`, `TimedOut` or `Pending`), `Message`, `Revision` and `CanUndo`. Read a `Pending` one with `status`.
- Singleton mode takes `--pairs`, a JSON array of 1–64 `{"find", "replace"}` objects, applied in order to the live source the bridge holds. A pair that matches zero or several times refuses the patch before a candidate exists. The bridge rebinds changed functions onto the live table and keeps state fields; undo restores the previous functions and source. A target stays in the mode of its first patch.
- Session IDs use 1–48 ASCII letters, digits, underscores or hyphens. The runtime folder is `__HarnessHotReload_<id>`.
- Flat mode (default) updates a mutable, flat, string-keyed export table in place. Supported values are functions, strings, booleans, numbers excluding NaN, Vector2, Vector3, CFrame, Color3, EnumItem, UDim, UDim2 and NumberRange. Exports must have no metatable.
- Each bridge accepts one mutation request at a time. The 8-second request watchdog faults the bridge if work is still pending when it fires.
- Each bridge retains up to 24 candidates, including failed evaluations.
- Undo restores one patch per target and advances that target's revision.
- Invoke reaches the live module, which a connector `require` does not. `--method` calls `module:name(...)` and `--function` calls `module.name(...)` with the `--args` JSON array, in its own thread. It waits up to `--wait` seconds (0–30, default 5) and returns `RequestId`, `Status` (`Running`, `Returned` or `Failed`), `Count` and `Values` keyed `"1"`, `"2"`… Instances return their full name and class; tables stop at depth 4 and 64 entries. The bridge keeps the last 24 calls and refuses calls while a patch is pending or after a fault.
- Run joins the files in order into one function, so a later file sees an earlier file's locals. They read the decoded `--config` as `Config` (default `{}`), `require` live modules and return values in the form invoke uses. Files are `.luau` in a dot folder of the project, such as `.harness/probes/`. Errors name the file and line when `--studio-id` is given.
- Gui works on `Client`. It lists visible, active buttons and text boxes in enabled `ScreenGui`s with `Path` (names for `--path`), `Class`, `Text` and the centre of the part on screen as `Input` and `Screenshot` points. Input coordinates leave out the top inset that screenshots include. It does not check whether another object covers the point. `--filter` matches the text or `/`-joined path in any case. Pages hold 50 objects (up to 200); pass `Next` as `--offset`.
- Watch records `Index`, `Time` (server clock), `Path`, `Kind`, `Name` and `Values` in one buffer of 512 events per bridge and counts the ones it drops. Pages hold 100 events (up to 200); pass `Next` as `--since`. Listeners add up across calls until `--stop` or the end of the bridge.
- Target operations take `--path <json>`, a JSON array of instance names. The stored source must have `--expected-digest` and the editor source must equal it.
- Text inputs are inline values or `-` for stdin; one input per command may read stdin. No script source read from Studio is printed or written to disk.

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
- `hooks|STALE|<file> <event>, …|run …` means the hooks in `.claude/settings.json` or `.codex/hooks.json` differ from what setup writes today, and names the setup command. The project's own hooks and entry order do not count. The line does not block.
- After changing either file, regenerate the sums from `tools/luau-lsp`: `shasum -a 256 luau-lsp LuauLSPCompanion.rbxmx > SHA256SUMS`.
- After a Studio restart the plugin starts automatically, derives the port from `game.PlaceId`, retries every 2 seconds until a server with the same PlaceId answers, resends the DataModel after a server restart and follows PlaceId changes. Unpublished places use PlaceId 0.
- The server serves one Studio session at a time. Other sessions get 409 until the owner clears, unloads or misses heartbeats for 10 seconds.
- Endpoints: `GET /info`, `GET /get-file-paths`, `POST /full`, `POST /clear`, on `127.0.0.1` and `[::1]`. The server refuses a port another process already answers on.

## lsp broker

`src/lsp.rs` · R / S · Keep a copy of each place's scripts and one luau-lsp per place, for the `lsp_*` and script tools.

| Cmd | Effect |
|---|---|
| `harness lsp serve [--idle-seconds <n>]` | Start the project broker; session start and the MCP server start it |
| `harness lsp status` | Report each place's port, plugin state and open documents |
| `harness lsp stop` | Stop the broker and its servers |
| `harness lsp query <diagnostics\|symbols\|navigate\|inspect\|edit> [--args <json>]` | Run one `lsp_*` tool from the shell |
| `harness lsp query search --args <json>` | Run [`search_scripts`](#script-tools) from the shell |

- One server runs per AGENTS.md `## places` entry, on port `20000 + PlaceId % 12768`. Sessions share the broker through a socket under `~/.cache/harness/lsp/` that carries no text. It exits 600 seconds after its last client unless `--idle-seconds` says otherwise.
- The workspace is an empty temp directory. The broker opens every script at a virtual path from text read into memory, and before each request one `execute_luau` call returns the scripts that changed in Studio since the last sync. Human edits and `multi_edit` calls both show up.
- The text is the one the script editor shows: an open draft where it differs from the stored source. Results, `check studio` and `inspect diff --studio` describe that text and list those scripts under `drafts`. Writes still check the stored source.
- A script whose text is not UTF-8 stays closed and is listed under `not_utf8`; naming it answers `not-utf8`. The rest of the place answers. Both lists hold up to 50 paths, with `drafts_total` or `not_utf8_total` when there are more.
- `place-not-connected` names the port when no open Studio has the place; `ambiguous-studio` when several do. Sibling scripts with one name are `ambiguous` and stay closed. Scripts under an instance with `HarnessBackup=true` stay closed.
- While any Studio with the place is in Play, the broker and `check project` answer from the last Edit snapshot and label the result `play-mode-stale`. A place never synced in Edit answers `play-mode`, and `lsp_edit` apply is refused until the playtest stops.
- With a baseline held under the session key, `lsp_diagnostics` marks each row `new` and counts `new_errors` and `baseline`; `new_only` returns new rows and fails only on new errors.
- `lsp_edit` with `apply` and the type writer commit through the batch writer.
- Workspace symbols list the scripts whose name contains the query, with line counts, before the server's declarations.
- Document symbols list functions, types and top-level names, one short row each; `all` adds local variables and parameters. `project_inspect` with a `place` lists one row per script with its path and line count, under `root` and with top-level `symbols` when asked, and counts vendored scripts under `vendored_skipped` unless the root is inside them. Both page at 12,000 characters of JSON with `next_cursor`.
- `lsp_navigate` and `lsp_inspect` take `name` in place of `column`: with `line` its first use on that line, alone its declaration in the script. A dotted name such as `Inventory.add` points at its last part. `at` in the result gives the name and position used, with the columns of other uses on the line under `also`. For navigation and hover, a position that holds no name is an error that lists the line's names.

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
| `harness check studio --studio-id <id> --path <instance path>` | Check Studio scripts: language-server diagnostics plus rule findings, as text rows |
| `… --summary` / `… --json [--new-only]` | Leave out the finding rows / print the whole report as JSON, with only the findings the session added |
| `harness check studio --changed` | Check the script a `multi_edit` hook event names |
| `harness check studio --studio-id <id> --invariants <json\|file\|->` | Check run mode, `Enabled` and property values, descendant counts and absent leftovers without reading scripts |
| `harness check harness --case <match>` | Run matching regression cases |
| `harness check harness --case style` | Check isolated passing and failing style fixtures and idempotent repairs |

- `check project` reports a stale `TOOLS.md` entry, relative Markdown links whose file or heading is absent (outside dot folders and the harness checkout), and each linked harness module outside `packages/vendored.json` that lacks a leading header comment (WRIT66) or has a public function without typed parameters and return (WRIT67). WRIT68 notes `any` in a public function's types and is advisory. The `modules` family in `tools/module_audit/` checks these over a `SourceSet`.
- With nothing wrong `check project` prints one `project-gate|READY|…` line that names each place and its Studio id. Notes that need attention, such as a place in Play or unpublished package edits, print above it. With errors it prints each on stderr, closes stdout with `project-gate|FAILED|errors=<n>` and exits 2.
- `check project` and the git pre-commit hook that setup installs (`harness hook pre-commit`; an existing hook moves to `pre-commit.local` and runs first) reject `*.lua`, `*.luau`, `*.rbxm(x)`, `*.rbxl(x)` and JSON instance maps outside `rblx-harness` and dot folders.
- Studio writes (script batches, organize, package and model pushes, persist, backups, session flags, `lsp_edit` apply) refuse a Studio whose list entry has `file` set or is not saved to Roblox: `local-place`, `unsaved-place`, or `unknown-studio` when the target is not listed.
- `check studio` runs its rules inside the language-server broker, which reads the place through its digest cache and fetches only scripts whose text changed; only findings return. An unmapped place or an unreachable broker falls back to a full read. It asks its language server for the named scripts' diagnostics (the broker syncs them first), and runs correctness, replication and style (with WRIT20 over the whole place) on them, plus WRIT66 and WRIT67 on harness-owned modules. Setup installs a Claude Code `PostToolUse` hook on `mcp__Roblox_Studio__multi_edit` that runs `--changed`; it always exits 0, returns new findings as context within 40 lines and 6,000 characters, blocks on new errors, and returns nothing on a clear run. It also blocks when a `replace_all` edit's `old_string` is still in the script's stored source or editor draft, naming the script, the string and both counts.
- `check studio` prints one row per script, `<path>|<status>|new_errors=<n>|old_errors=<n>|advisories=<n>`, where the advisories count old and new and include Luau lints. One row per new finding follows, then one per named script it did not find or rule family that did not run. The last line is `types: checked|…` with the language server's totals, or `types: not checked: <reason>`. A script's status is `blocked`, `unrun` (types not checked), `unavailable` (a rule family could not run) or `clear`. `--json` keeps the report's fields; with `--summary` it holds per-script counts under `scripts` instead of findings. `studio source persist` and `edit_script` return the report's status and rows as JSON.
- The hook tells one session each thing once: an advisory while its line reads the same, wherever edits move the line, and the reason a part of the check cannot run. When no part can run, it says so once, and later edits return at once while a recheck runs in its own process, at most one a minute; the first edit after a recheck succeeds is checked again. `replace_all` leftovers are still checked meanwhile. The session is the event's `session_id`. Without one the hook runs in full and repeats itself. `~/.cache/harness/hook/` holds one file per session with hashes and a time, removed after 7 days without use.
- `check studio` also runs its rules and diagnostics on the session baseline's text (key: the hook event's `session_id`, then `CODEX_THREAD_ID` or `CLAUDE_CODE_SESSION_ID`). A finding is `new: false` when the same rule or diagnostic code fired on the same whitespace-normalized line of the same script at the baseline. Only new errors set `blocked`; `baseline` counts the old errors and findings. Without a held baseline every finding is new.
- Status `missing` (a named script was not found, is ambiguous or sits under a `HarnessBackup=true` subtree) and `unrun` (the language server did not answer, or the place is unmapped) exit 2, as does `blocked`.
- `--invariants` takes a JSON object inline, from stdin with `-`, or from a project-relative file. Its keys, all optional: `mode` (the Studio list mode, in any case), `enabled` (path to expected boolean), `counts` (`path`, optional `class`, and `equals`, `min` or `max` over descendants), `absent` (paths), `properties` (path to an object of expected values) and `absent_names` (names, or `{"name", "under"}`, that no instance below `under` may have; default the place's services). It prints JSON with one row per invariant with `found` and `pass`, and exits 2 when any fails. An `absent_names` row lists up to 5 paths under `at`.
- A `properties` path is an instance path, or `settings/<Name>` for a Studio settings object: `{"settings/Network": {"IncomingReplicationLag": 0}}`. Expected values are booleans, numbers, strings or null. An enum value is its item name, an instance value its path, and other engine types their text, such as `"0, 5, 0"` for a Vector3. Numbers with a fraction compare at 32-bit precision.
- Claude Code hooks run `harness --root "${CLAUDE_PROJECT_DIR}" …`. Without `--root` the harness uses the nearest folder above the working directory that holds both AGENTS.md and manifest.json. The `--changed` hook blocks, once per session, when that AGENTS.md has no `## places` block.
- Setup installs the spill guard, `harness hook spill-guard`. Before a Studio MCP `script_read`, whole or ranged, it refuses one whose numbered text would pass 24,000 characters, and names the lines that fit. It renames a ranged read's `end_line_one_indexed` to `end_line_one_indexed_inclusive` and leaves the call to the user's permission rules. When a `script_read` or `multi_edit` path does not resolve and one script with a dotted name fits it, it refuses the call and names `read_script` or `edit_script` with the exact path. Other paths, and calls Studio does not answer within 10 seconds a request, go through. After `script_read`, `execute_luau` and `script_grep` it deletes the spill files those tools saved and asks for smaller reads, also when a result's text passes 24,000 characters. It reads only counts and instance paths from Studio.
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
| `harness inspect diff --studio --drafts [--place <name>] [--path <instance path>]...` | Compare uncommitted editor drafts with stored source |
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
- Repeat `--path` to reserve more scopes. Identical requests reuse the token. Changed scopes replace it. Root IDs default to `CODEX_THREAD_ID` or `CLAUDE_CODE_SESSION_ID`. Subagents receive explicit owner and parent IDs. Git's common directory stores leases; a project outside Git keeps them under `~/.cache/harness/coord/`, keyed by its root. A refused request returns its cause in `error`. Expiry stays unknown. Use `--pid <pid>` for cleanup after a known owner process dies. Setup adds `SubagentStop` and `SessionEnd` cleanup subject to native hook trust. Leases coordinate cooperating writers.
- One agent drives Studio at a time: play, keyboard and mouse input, character navigation and opening or closing places. Setup installs a Claude Code `PreToolUse` hook (`harness hook drive`) on those Studio MCP tools that takes or renews `studio:#drive` for 10 minutes per call and refuses the call while another agent holds it. Stopping play shortens the lease to a minute; session or subagent end releases it.
- Studio scopes are stored as `studio:<PlaceId>/<instance path>` and conflict across every worktree and project that names the PlaceId, because the place is shared. The drive lease holds within one lease store: a Git repository with its worktrees, or one project outside Git. `--instance` takes an instance path; a dot path must resolve through the broker to one script or folder in the open place, or `coord begin` exits 2 with state `refused`. `coord begin` with Studio scopes asks the language-server broker to hold that place's baseline under the owner.
- `--drafts` makes one Studio read in stopped Edit. It lists each script whose editor text differs from its stored source, with both digests and line hunks; CRLF and LF count as equal. `--path` limits it to a script or folder and splits a dot path at every dot. Changes that do not fit one Studio reply are listed as `omitted` with `preview_complete=false`; name one script with `--path`. A path that does not resolve exits 2. It prints to stdout and caches nothing.
- Studio baselines live only in the broker's memory: the MCP server takes one per session (key `CODEX_THREAD_ID` or `CLAUDE_CODE_SESSION_ID`) at start. A place that is not open waits, and its first sync fills the baseline. `inspect diff --studio` returns added, removed and changed scripts by instance path with one hunk each, prints to stdout and caches nothing.
- No command writes script text read from Studio to the project, `~/.cache/harness` or `TMPDIR`; the sentinel case in `check harness` runs every Studio-reading command and tool against a fake Studio to hold this. Caches and artifacts live under `~/.cache/harness`. Session audit estimates visible payload separately from recorded usage; neither measures savings. Never execute transcript text. Keep exact literals, restrictions, and source revisions.

## Active-session source commands

`src/studio.rs` · R / S · Read source digests, run draft modules and persist accepted source in Studio.

| Cmd | Effect |
|---|---|
| `harness studio source snapshot --side <side> --path <json>… [--studio-id <id>…]` | Return stored and editor source digests of each script |
| `harness studio source run --path <json> --method\|--function <name> [--args <json\|->] --studio-id <id>` | Call a module function from current editor text in stopped Edit |
| `harness studio source persist --studio-id <id> --path <json> --expected-digest <digest> <--source <text\|-> \| --pairs <json\|->>` | Write accepted source in one batch-writer commit |

- Snapshot and run send their Luau and print the decoded reply with `--studio-id` or `--place`, as [hot_reload](#hot_reload) actions do, and print the Luau without them.
- Snapshot accepts `Edit`, `Server`, or `Client` and returns `Scripts`, one `Path`, `StoredDigest`, `EditorDigest` and `DraftMatches` per `--path`, never source text. Digests use the `fnv1a32:<hex>:<length>` form.
- Run loads the module and every ModuleScript it requires from editor text, each once per call, so it sees drafts that a connector `require` misses. `--method`, `--function`, `--args`, `Status`, `Count` and `Values` work as in `reload invoke`. `Modules` lists each module's `Path` and whether `draft` or `stored` text ran. It changes no stored source. The call has to return within 40 seconds.
- Persist runs in stopped Edit as one `apply_batch` commit that refuses unless the stored source still has `--expected-digest` and has no differing editor draft. `--pairs` applies the playtest's find-and-replace pairs to the current Studio source first. It prints the committed digest and, under `checks`, the `check studio --changed` result for the written script. The commit stands whatever the checks find. Exit 2 means refused, 3 means Studio is unavailable.
- `edit_script` runs `persist --pairs` for agents; see [script tools](#script-tools).
- See [hot_reload](#hot_reload) for supported playtest patches.
- `harness studio boot [--place <name>]` takes its type verdict from the place's language server (`diagnostics`: errors outside `_Index`, `Packages`, `Modules` and `Tests`), then playtests. A place AGENTS.md does not map, or a server that cannot answer, exits 3.
- `harness studio census --studio-id <id>` scans the place's own scripts, read into memory, for `:Destroy()` and `:Clone()` on large models.

## script tools

`src/mcp/scripts.rs` · R / S · Search a place's scripts, and read and edit one by instance path, dotted names included.

| Cmd | Effect |
|---|---|
| `search_scripts` (MCP) | Return the lines across a place that match 1–16 `queries`, with their paths and line numbers |
| `read_script` (MCP) | Return numbered lines of one script, whole, by `start_line` and `end_line`, or the lines that contain `find` |
| `edit_script` (MCP) | Commit 1–64 `{"find", "replace"}` `pairs` to one script in stopped Edit and return its check result |

- Name the Studio with `place` or `studio_id`; a project with one place needs neither. The place must be in the AGENTS.md `## places` block.
- `search_scripts` matches plain text within one line, case included; `regex` reads the queries as Rust regular expressions. `root` limits the search to a folder, service or script, and `context` adds up to 10 lines on each side. Results name each query's line count, and a hit names its queries when there are several.
- Vendored code is left out and counted under `vendored_skipped`: `_Index` folders and the paths in `packages/vendored.json`. `vendored` or a root inside such a folder includes it.
- A search returns up to `limit` hits (100, at most 500) within the page size below; ask for the rest with `cursor=next_cursor`. A line over 300 characters is cut around its first match and marked `clipped`.
- `read_script` returns the text the editor shows. `draft` is true when it differs from the stored source, and `digest` is always the stored source's. `find` is plain text within one line.
- A result holds at most 12,000 characters of JSON, below the length at which clients save results to disk. Ask for the rest with `start_line=next_line`. A line too long for a page is cut and its number listed in `clipped`.
- While the place plays, `search_scripts` and `read_script` answer from the last Edit snapshot with `stale: play-mode-stale`, and `edit_script` is refused.
- `edit_script` runs [`persist --pairs`](#active-session-source-commands), so each find must match exactly once, an open draft refuses the edit, and the commit stands whatever the checks find. `expected_digest` refuses a script that changed since it was read; it defaults to the digest at the start of the call.
- All three ask the [broker](#lsp-broker). A broker started by an older harness answers `unknown-tool`; stop it with `harness lsp stop` and retry.

## Test sessions

`src/studio_session.rs` · R / S · Run test sessions and address Studio windows by tag.

| Cmd | Effect |
|---|---|
| `harness studio session start --tag <edit tag> --clients <0–8> [--enable <LIVE name>]` | Start a test with that LIVE pair, or with none, and wait for every player |
| `harness studio session keepalive --tag <tag> [--for <s>]` | Poke each window of a running test every 10–15 s until it ends |
| `harness studio session network --tag <tag>… [--delay <ms>] [--jitter <ms>] [--loss <percent>]` | Set the network conditions of the clients and wait for the ping to settle |
| `… network --tag <tag>… --reset` | Put back what each client had before |
| `harness studio session end --tag <edit tag>` | End the test, reset its network conditions and restore the recorded Enabled flags |
| `harness studio wait --tag <tag>… --path <path> --timeout <s> [--attribute <name>]` | Wait until the attribute is set in every window |
| `harness studio sessions [--end <edit tag>]` | List the living Studio windows with their tags; stop one Edit's test processes |
| `harness studio window --tag <tag> --size <W>x<H>` | Resize the window a tag names (macOS) |

- A LIVE pair is one server Script and at most one client script that share the name `LIVE.<Name>`. `start` enables the pair `--enable` names, disables every other enabled LIVE script, and records the flags in `.harness/sessions/<studio id>.json`. A second pair or a running session is refused.
- The test starts with `ExecuteMultiplayerTestAsync` in a spawned thread, with `SkipReview=true` added to `--args`. With `--clients 0` it starts with `ExecuteRunModeAsync`: the Edit window itself runs the server, and no other window opens. Both end through `EndTest` on the server.
- `start` returns `windows`, the server first: each with `studio_id`, `tag`, `side` and, for a client, `player`. An unsure match leaves `tag` null.
- A start with no full player count after `--timeout` (90 s) or a busy launch is hung: the harness ends that Edit's test processes, waits `--settle` (20 s) and relaunches once. `hung` gives each hung launch's `reason` and `lost_clients`: a client that did not join, its Roblox log and the last load errors in it. A client that had already closed has no `pid`.
- `start` takes the [drive lease](#evidence) and refuses while another agent holds it, `keepalive` and `wait` renew it, and `end` or a failed start releases it. `--owner` defaults to the agent host's session. A lease passed as `--lease <n>` stays with its holder.
- `keepalive`, `network`, `wait`, `studio output --out` and `studio artifact --path` take the tag or `--studio-id` of any test window. An Edit window stands for the test it runs, whoever started it: its server, or with `--side Client` every client. `network` acts on every client, and `studio output` reads every window. All but `keepalive` take several names.
- `wait` defaults to the attribute `Done`, where `false` counts as not set. `--error-attribute` (`Error`) ends the wait with exit 2 and its text in `error`. `--progress-attribute` (`Progress`) prints a line on each change. It pokes the test's other windows every 10 s. It reports `done`, `closed` when a window went away, `unrun` on timeout, or `missing` when the path did not resolve; all but `done` exit 2. For a run folder, `HarnessRun_<run id>`, `missing` also names the `run`: the folder goes once its results are collected.
- `network` writes the six delay, jitter and loss properties of `settings().Network` in each client window. Values apply each way, so a delay of 100 ms adds 200 ms of ping. Giving one of the three sets the others to 0. Delay and jitter go to 1000 ms and loss to 0.5 percent. Without values it reads. `settled` means the last four readings agree with each other and with the added delay; `unsettled` after `--settle` (30 s) exits 2. `session end` resets its own clients; reset another test before it closes.
- A tag such as `client-M4XD` names one Studio process by pid and start time, with its window, role, place and `studio_id`. It stays the same until the process ends and is never given out again. Tags live in the memory of the project's language-server broker: a restarted broker or another project's makes its own, and nothing writes them to a file.
- A command given an ended or unknown tag refuses before anything moves and lists the living tags. `sessions --end` refuses a tag that is not an Edit window and never stops Edit. `window` refuses when the process does not show exactly one window titled `… Roblox Studio`.
- The broker matches a `studio_id` to its process by asking it for replies of random sizes and reading which Studio process sent that many bytes to the connector (macOS). An unsure match leaves `studio_id` empty and `why` gives the reason; `untied` lists connector entries without a window. `session start` and `end` need a sure match.
- Every Studio process without a test task is an Edit window, however it was opened.
- Commands that take `--studio-id`, except `studio screen`, and `session start` and `end`, also take `--place <Name>`: the one open Edit Studio holding that AGENTS.md place is used. `session`, `wait`, `output` and `artifact` also find it in Play when no other window holds the place.

## Studio screen

`src/studio_link/screen.rs` · R / S · See and click Studio through its connector, whether or not the Mac is locked.

| Cmd | Effect |
|---|---|
| `harness studio screen state` | Print `locked` or `unlocked` (macOS) |
| `harness studio screen capture --studio-id <id> --side <Client\|Edit> --out <file.jpg>` | Save one picture of the view Studio is showing |
| `… capture --studio-id <id> --window <name> --out <file.png>` | Save one picture of an open built-in window |
| `… click --studio-id <id> --side Client --path <path> \| --x <n> --y <n>` | Left-click a running client's view |
| `… click --studio-id <id> --window <name> --x <n> --y <n>` | Left-click in an open built-in window |
| `… press --studio-id <id> --side Client --key <KeyCode>` | Press and release one key in a running client |

- Studio can stay in the background. Each reply is one JSON line with `screen`: `locked`, `unlocked`, or `unknown` when the console session cannot be read. Exit 2 means refused, 3 means Studio is unavailable.
- Pictures, clicks and key presses wake the display first and hold it awake for the call. While it sleeps, Studio draws nothing and keeps input until it wakes. On a Mac that asks for no password after sleep, waking also clears `locked`.
- A password lock stays: captures work once the display is awake, but clicks and key presses are unmeasured. That reply carries a `note` to read the effect back. `sent` means the connector accepted the input.
- Real screen only, named in `needs_real_screen`: a test server's view, input to the Edit view, typing in a window, native windows such as Properties and Output, and dialogs.
- Pictures go in a dot folder of the project. `--out` replaces an existing file.
- `--window` matches a window or plugin name, such as `Explorer`, `AssetManager` or `MaterialManager`. The window must be open. Windows that show script text and installed plugins' windows are refused. During Play, windows owned by the Edit datamodel are refused, because they draw blank.
- `--path` takes a GuiObject from `LocalPlayer`, `game` or `Workspace` and clicks its center. `--x` and `--y` use `AbsolutePosition` space: in a view picture subtract the top bar inset from `y`; in a window picture use the pixels as they are.
- Input takes or renews the `studio:#drive` lease for `--owner` as the driving hook does, for 10 minutes, and is refused while another agent holds it. `--owner` defaults to `CODEX_THREAD_ID` or `CLAUDE_CODE_SESSION_ID`; a subagent passes its own agent ID. With a lease from `harness coord begin --drive`, pass its `--owner` and `--lease`.
- `--place` is not read, because it finds only a Studio in Edit.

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

`src/transfer.rs` · R / S · Carry harness packages into stopped Studio Edit and remove them.

| Cmd | Effect |
|---|---|
| `harness packages list` | Print each package name, source path and default parent, then the `Jest` set |
| `harness packages push <name\|Jest\|--all> --studio-id <id> [--parent <path>] [--replace]` | Build an in-memory `.rbxm`, send it, check digests and parent it |
| `… [<name>] --git <rev>:<dir> --parent <path>` | Push a folder or script as committed at `<rev>` in the project's Git repository |
| `harness packages remove <name\|Jest\|--all> --studio-id <id> [--parent <path>]` | Remove roots that carry the `HarnessPackage` attribute |

- Units are the children of `packages/<Service>/<Container>/`, files directly under a service, and `TestSupport` from `shared/test_support` (default parent `ReplicatedStorage`). Pass a bare name or a path such as `ReplicatedStorage/Packages/MicroProfiler` when names repeat.
- `Jest` is a set: `_Index`, `jest`, `JestGlobals` and `jest.config` under `ReplicatedStorage.Packages`, then `TestSupport`. Names are case-sensitive; `jest` is the one module.
- A folder becomes a `Folder`, or a script when it holds `init.luau`, `init.server.luau` or `init.client.luau`. `X.luau` is a `ModuleScript`, `X.server.luau` a `Script` and `X.client.luau` a `LocalScript`. A vendored package's tree descriptor may only point `tree.$path` at a subfolder. `*.model.json` carries `className`, `name` and `children` only. Other files are skipped.
- The root carries `HarnessPackage` and `HarnessRevision` (harness commit, `+dirty` when package sources differ); each script carries `HarnessDigest`.
- Base64 chunks of at most 4 MiB go into `shared.__HarnessTransfer[<id>]`. The commit call decodes, deserializes, refuses any digest mismatch, missing or extra script, creates missing parent Folders below the service, parents the package and clears the slot. An existing target needs `--replace`, which swaps it inside the same call as one undoable change.
- `--parent` takes an instance path and is refused with `--all` and with a set. Output is `packages-push|PUSHED|…` or `packages-push|FAILED|…` per package; any failure exits 2. A commit whose reply is lost has an unknown outcome: inspect the target before retrying.
- `--git` names the path from the repository root, as `git show` does, and needs `--parent`. The name defaults to the last path component. Regular files are extracted to a temporary folder that is removed after the push; `HarnessRevision` is `git:<commit>`.
- `remove` finds roots by their `HarnessPackage` value, takes them all out in one connector call, which is one undo step, and skips `HarnessBackup=true` subtrees. A name that several roots carry needs `--parent`. An untagged instance in the package's place refuses the whole request. The `Jest` set names its default parents. `--all` also removes packages that `studio organize` or `scaffold module` pushed. Output is `packages-remove|REMOVED|…`, `…|MISSING|…`, `…|NONE|…` or `…|FAILED|…`; a refusal or an empty removal exits 2.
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
- `check project` errors on `missing`, `behind`, `foreign` and `place-code-in-package` in each open mapped place, and notes `changed` and `ahead`. Without recorded packages it prints nothing about them.
- The harness never publishes package versions, never writes `AutoUpdate` or `Status` and never moves a `PackageLink`.

## Jest driver

`shared/test_support/JestDriver.luau` · S · Run Jest Roblox 3.21.0 specs in stopped Studio Edit.

| Cmd | Effect |
|---|---|
| `require(TestSupport.JestDriver).Start(roots, { runId = "edit-1", testPathPattern = "Signal[.]spec$", testNamePattern = "Fire" })` | Start matching specs in a spawned thread and return the run ID at once |
| `… .RunAsync(roots, options)` | Run in the calling thread and return the result |
| `drafts = true` in either call's options | Run specs and the modules they require from current editor text |

- Push the driver and the bundled Jest packages with `harness packages push Jest --studio-id <id>`. Pass a nonempty array of project roots, each with a `jest.config` ModuleScript. The bundled package root already has one.
- `Start` keeps the connector call short for a suite of any length. Collect the result with `harness studio output --wait`.
- The result names every failing test, up to 32, with the first line of its message; `failed` counts them all. A suite that could not run counts as one failure under its path.
- With `drafts`, a module whose editor text differs from its stored text runs from the editor text and is marked `draft`; the rest run from stored text. `jest.config` and packages it loads run from stored text. The result's `text` is `editor` or `stored`.
- Each run records the source digests of every `*.spec` module under the roots, each spec's same-named sibling, and any `subjects` modules, at most 128. A `drafts` run records the text that ran, adds every required draft, then other required modules outside `_Index` while there is room, and is compared with editor text. `test_decode` reports the run `stale` when one differs from the scripts in the Studio named by `studio_id`. A `harness studio output` decode checks against its `--studio-id` Studio.
- Both patterns are optional Jest regular expressions. Use a unique `runId` for each invocation. Decode the saved log with `test_decode`, using script `JestDriver`, the emitted side, and that run ID. A filter that runs zero tests reports `unrun`. See [testing practice](shared/skills/rblx-test/references/practice.md) and the [buffer protocol](shared/skills/rblx-test/references/buffer.md).

## TestSupport helpers

`shared/test_support/` · S · Drive and measure tests in Studio.

| Cmd | Effect |
|---|---|
| `harness scaffold module --test LIVE.<Name> --place <Place> --studio-id <id>` | Create a LIVE server Script and client LocalScript of that name, one under each Tests folder, and print their digests |
| `Runner.RunAsync(driver, spec)` | Run one spec; `spec.subjects` lists modules whose digests the run records |
| `Runner.RunAsync(runId, spec)` | Run a spec from any caller under a run ID, with no driver script in the place |
| `context:series(id, limit)` · `context:sample(series, value, index?, detail?)` | Keep the worst sample of a quantity and check it once against `limit` |
| `context:within(id, actual, expected, limit, index?, detail?)` | Check one value; `index` and `detail` print on failure |
| `context:case(id, { frameRate?, tolerance? }, body)` | Run a case, record its rates and gate it on frame rate; returns `pass`, `fail` or `unrun` |
| `PeerTiming.new()` · `Stamp` · `Observe` · `Summary` | Time events between server and clients on the server clock; `Publish` and `Watch` carry stamps in attributes |
| `RemoteCensus.new([limit])` · `Record` · `Report` | Count sends, peak, mean and p95 bytes per remote; flag unreliable sends over `limit` (default 900 B) |

- The LIVE halves pass `check studio` and run only in a Studio playtest after `RunId` is set on them.
- A Runner run records the driver's and each subject's source digest. `test_decode` reports the run `stale` when one differs from Studio. A copy whose source reads empty is not recorded.
- `Runner.run` remains an alias of `RunAsync`.
- A run without a driver makes the folder `HarnessRun_<runId>` in `ServerStorage`, or in `ReplicatedStorage` on a playtest client, and destroys it after collection. Its records print under the script name `Runner`. `runId` takes 1–80 letters, digits, `_`, `.`, `:` or `-`; use each once.
- That folder carries `Progress` (the phase, the case ID or the text of `context:progress(text)`), `Error` (the first failure, or why the run did not pass) and `Done` (the final status, set after the records print), beside the attributes a driver gets. Set `Collected` to end the collection wait, `spec.collectionTimeout` seconds (default 30).
- Wait for it with `harness studio wait --path ServerStorage/HarnessRun_<runId> --attribute Done`. For `studio artifact`, write with `Artifact.Write(context.driver, runId, value)`; `context.driver` is the driver or that folder.
- A series fails as `ID VALUE limit LIMIT at INDEX: DETAIL`, and when it has no samples. A `detail` function is called only for a new worst sample over the limit. A series settles when the case that declares it ends, or else with the workload; at most 64 are open at once.
- A case records its average frame rate, its worst one-second frame rate, its mean physics rate and its mean ping in milliseconds; the server reads its slowest player. With `frameRate`, `tolerance` is required, both in fps. When the average or worst second leaves the tolerance, the case is `unrun`, counts as skipped, its checks do not count and the run cannot pass. Runner does not set the frame rate. An error in a case fails that case and the next one runs. At most 64 cases, not nested.
- PeerTiming and RemoteCensus `Check(…, context, …)` turn their results into Runner checks.

## Test results and captures

`src/buffer.rs` · R · Collect test output and decode saved buffers.

| Cmd | Effect |
|---|---|
| `harness studio output --studio-id <id> --side <side> --script <name> --run <id> --wait <seconds>` | Collect and decode complete test buffers |
| `harness studio output --tag <tag>… --out <folder>` | Save each window's console text |
| `harness studio artifact --studio-id <id> --driver <path> --run <id> --out <file>` | Collect a TestSupport artifact to a file |
| `harness studio artifact --tag <tag>… --path <path> --attribute <name>… --out <folder>` | Save named attributes of an instance from each window |
| `… --all` | Save every attribute of the instance and its descendants |

- Read the [test procedure](shared/skills/rblx-test/references/procedure.md) and [buffer protocol](shared/skills/rblx-test/references/buffer.md) when authoring tests or collecting output.
- Collect output without Play or Luau execution. Use `--since <snapshot>` to retain transport across rotation, including the full new log. `--contains <marker>` filters display only. Errors stay visible and in the artifact. Use `--input <log>` for saved console deltas. Reuse baselines only for the same Studio and run.
- Stopped Edit is not a server, so the Jest driver prints CLIENT records there. A side mismatch or missing output names the side to collect.
- Use `test_decode` for a saved buffer run and `test_compare` for its paired timings. Both take the log path, side, script and run ID.
- A decode prints one `FAILED|<name>|<reason>` line per listed failure, one `CASE|…` line per case and, for a run on editor text, `TEXT|editor|drafts=<n>|<paths>`.
- Artifacts take an instance path for `--driver` and unique run IDs. The collector defaults to Edit or the running Server. Pass `--side Client` for client artifacts. It collects up to 16 MiB in 32 KiB pages.
- `--out <folder>` is a project-relative folder in a dot folder. Each window gets its own folder there: `server`, `client-<player>` or `edit`. [Test sessions](#test-sessions) says which windows a name stands for.
- Console text goes to `console.log`. A text value goes to `<instance path>/<attribute>.json` when it is a JSON object or array, else `.txt`. `index.json` lists every value with its type, length, digest and file; other types keep their value there.
- Attribute values come from one snapshot in pages under the connector's size limit, and each is checked against its length and digest. A missing instance, a missing attribute or a failed check exits 2 after the other windows are saved.
- Timing comparison validates group, count, and threshold alignment and reports timing deltas and a conditional setup/script/teardown estimate. Apply the [performance evidence rules](shared/skills/rblx-optimize/references/measurement.md) before drawing conclusions.
- Follow the [capture procedure](shared/skills/rblx-test/references/captures.md) to collect runner profiling windows.

## profile

`tools/profile/` / `src/profile.rs` · R / S · Capture profiling evidence in Studio and save exports locally.

| Cmd | Effect |
|---|---|
| `microprofiler_snapshot` (MCP) | Capture a bounded MicroProfiler window, save viewer-data JSON, HTML and the full report, and return a summary |
| `studio_stats` (MCP) | Sample Stats for long memory trends in a running client or server |
| `harness profile luau --emit-harness <side> [--seconds <n>] [--frequency <hz>]` | Print Script Profiler capture Luau for `server`, `client`, or `both` |

- Select `studio_id` and datamodel `Edit`, `Client` or `Server` for `microprofiler_snapshot`. Set `duration_seconds` from 0.05 to 5 (default 0.5) and `frames` from 1 to 256 (default 32).
- The summary holds project-relative paths under `.harness/captures/`, `frame_interval_ms`, `event_coverage` counts, `slowest_frame`, `worst_frames`, the 5 largest memory counters and the `physics` block. Frames carry both frame IDs, intervals and coverage flags.
- `worst_frames` lists up to 5 of the slowest frames with full CPU event coverage, each with its top 8 CPU, GPU and script scopes and GPU active time. `coverage_warning` gives the counts when fewer than 5 frames have it. `slowest_frame` may lack events; use its interval only when `cpu_partial` is true.
- `report.json` at `report_path` keeps every frame's coverage by thread, the full scope rows and every leaf memory counter. Read frames with `profile_frames` and counters with `profile_memory` from `viewer_data_path`.
- `studio_stats` reports `physics_step_with_scripts_ms`, which also counts PreSimulation and PostSimulation handlers; `microprofiler_snapshot` returns the `physics` block that splits them.
- A timer, group, thread or counter name that is not UTF-8 reads as `Timer #<id>`, `Group #<id>`, `Thread #<id>` or `Counter #<id>`. A counter sample that is not a finite number is left out.
- To save an existing runner window, supply `runner_path` and `run_id` in place of duration and frame limits. The place's `TestSupport` picks that window's worst frames, so push it again after the harness changes it.
- Use [frame_census](#frame_census) for saved viewer-data and [capture rules](shared/skills/rblx-test/references/captures.md) for live windows and runner captures.
