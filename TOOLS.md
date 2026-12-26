# Tools

See the [shared tool rules](shared/CORE.md#tools). This file maps what exists. `--help` after any command prints its flags, defaults, limits and one example.

## Conventions

`*` · R · command notation and the rules every entry shares.

| Token | Meaning |
|---|---|
| `R` / `S` / `N` | Local files / Studio / network |
| `H` | Harness checkout root |
| `…` | Repeat the command prefix of the row above |
| `<value>` / `[value]` | Required / optional |
| `<studio>` | `--studio-id <id>`; where `--help` says so, `--place <Name>` finds the one open Studio that holds that AGENTS.md place |
| `<tag>` | `--tag <tag>` from `studio sessions`, or `<studio>`; repeat it for several windows |

- Commands, `lsp_*` tools, `read_script` and `edit_script` take an instance path as a JSON array of names, a `/` path with `%XX` escapes, or a dot path. A dot path names a script only when exactly one script matches and no matched name holds a dot. Container paths (`--parent`, `--driver`) split a dot path at every dot.
- Exit 0 means done. Exit 2 means refused, failed or blocked. Exit 3 means Studio or a local cache is unavailable; a Studio call may still have run.
- No command writes script text read from Studio to the project, a cache or a log. The sentinel case of `check harness` holds this. Files a command saves go in a dot folder of the project, such as `.harness/`.
- Studio writes run in stopped Edit of a cloud-saved place that the AGENTS.md `## places` block maps. They refuse `local-place`, `unsaved-place` and `unknown-studio`.
- Script writes go through one batch commit. It checks each script's digest, restores every script on failure and is one undo step.
- A text input given as `-` reads stdin, one per command. Long results page; pass the cursor the page returns.
- Checks, the broker and removals skip subtrees under an instance with `HarnessBackup=true`.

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

- Put `--root <project>` before the family. `--help` after a family or a command prints its usage, flags, defaults, limits and one example.
- Regenerate this entry with `harness docs tools`.

## rblx_harness MCP

`src/mcp.rs` · R / S · Project tools served to agents.

| Group | Tools |
|---|---|
| Find code | `project_inspect`, `search_scripts` |
| Read and edit scripts | `read_script`, `edit_script` |
| Create code | `write_boilerplate` |
| Language server | `lsp_diagnostics`, `lsp_symbols`, `lsp_navigate`, `lsp_inspect`, `lsp_edit` |
| Engine facts | `api_access` |
| Test results | `test_decode`, `test_compare`, `debug_console` |
| Live profiling | `microprofiler_snapshot`, `studio_stats` |
| Saved profiles | `profile_frames`, `profile_flamegraph`, `script_hotspots`, `profile_memory`, `microprofiler_scopes` |

- Each tool's description says when to use it; its schema holds its arguments and limits. Paths are project-relative. Long results page.
- Find shared modules with `lsp_symbols`; `lsp_inspect` hover reads their header comments.
<!-- END rblx-harness tools -->

## setup and docs

`src/setup.rs` / `src/toolchain.rs` / `src/docs.rs` · R / N · Install the harness into a project or this checkout, and write the generated tool index.

| Cmd | Effect |
|---|---|
| `harness setup --harness` | Initialize this checkout |
| `harness setup --project <project> (--from-state \| --manifest <file>)` | Set up a project from its saved `manifest.json` or a given one |
| `harness setup permissions [--install \| --relink]` / `… codex-permissions` | Check or install the optional Claude Code or Codex permission profile |
| `harness scaffold project <status\|answer\|emit>` | Record new-game answers; `emit` writes only `manifest.json` and the guidance files |
| `harness scaffold dependency <status\|init\|setup> [--yes]` | Install the harness dependency into a project |
| `harness docs tools [--check]` | Write the managed harness block of `TOOLS.md`, or exit 2 when it is stale |
| `harness mcp --list` | Print the MCP server's instructions and every tool's schemas as JSON |
| `harness --version` | Print the version, the build commit (`+dirty` when sources differed) and the build time |

- Setup installs Lute 1.0.0 from its upstream release with a verified SHA-256, on macOS arm64, Linux arm64 or x86_64, and Windows x86_64. luau-lsp is the tracked [Studio build](tools/luau-lsp/README.md).
- Setup keeps the user-level Serena MCP server off in the project and restores that on each run.
- Lute takes only relative and alias requires, cannot read stdin and runs interpreted. Rules receive script text from the harness over loopback: never give Lute a script file.
- `docs tools` replaces the block between the markers. Its MCP rows follow `TOOL_GROUPS` in `src/docs.rs`.
- `packages/vendored.json` maps a module path under `packages/` to a one-sentence summary; a folder key covers the folder. Listed modules keep their source unchanged and skip header and type checks.
- `scaffold project emit` refuses a folder that already holds Luau, model or place files.

## hooks

`src/hooks.rs` · R / S · Lifecycle hooks that setup installs for agent hosts.

| Hook | Event | Effect |
|---|---|---|
| `harness hook session-start` | Session start, MCP server start, project setup | Verify and install luau-lsp and its plugin, start the broker, and print one line per file, place and stale hook |
| `harness check studio --changed` | After a Studio `multi_edit` | Check the edited script, return new findings once per session, and block on new errors or `replace_all` leftovers |
| `harness hook spill-guard` | Before and after Studio script reads, edits and Luau runs | Refuse a read over 24,000 characters and name the lines that fit, route dotted script names to `read_script` and `edit_script`, and delete spill files |
| `harness hook drive` | Before Studio play, input, navigation, and opening or closing a place | Take or renew the `studio:#drive` lease for 10 minutes; refuse while another agent holds it |
| `harness hook coord` | Subagent stop, session end | Release that agent's leases |
| `harness hook pre-commit` | Git pre-commit | Reject script, model and place files in the staged changes; an existing hook moves to `pre-commit.local` and runs first |

- Hooks run `harness --root "${CLAUDE_PROJECT_DIR}" …`. Without `--root` the harness uses the nearest folder above the working directory that holds both AGENTS.md and manifest.json.
- Session-start lines read `luau-lsp|OK|sha256:<8>`, `companion|INSTALLED|sha256:<8>` and `lsp:<Place>|PENDING|127.0.0.1:<port>|…`. After a blocker, the `lsp_*` tools, `studio_stats` and `microprofiler_snapshot` refuse until a later check passes.
- `hooks|STALE|…` and `harness-binary|STALE|…` name the setup or install command that fixes them. Neither blocks.

## api

`tools/api_dump/` · R / N · Look up engine access, docs and reviewed behavior.

| Cmd | Effect |
|---|---|
| `harness api access <Class\|Class.Member>... [--json]` | Look up members, or classes with their ancestors |
| `… inventory <Class> [--json]` | List declared and inherited properties with their restrictions |
| `… behavior <name\|topic\|words>... [--json]` | Read what the harness has measured: house notes, behavior records and reference lines; run it before a probe |
| `… batch <access\|inventory\|behavior> <query>... [--json]` | Run several of these lookups in one reply |
| `… doc <Class.Member\|Class\|page[#heading]>...` | Print the docs text of members, classes, datatypes, libraries, enums, globals or pages |
| `… docs <text>` | Search the Creator Docs text; each hit names its page, line and heading or member |
| `… find <word>...` | List classes, members, enums and enum items by name, with kind and tags |
| `… enum <Enum>` / `… class <Class> [--all]` | List an enum's items / a class's own members with signatures and summaries |
| `… --sync` | Refresh the API and documentation caches over the network |
| `… --emit-globals` | Write the API globals cache that style checks need |
| `… --check-overlay` | List house notes whose class or member left the dump |

- Rows are `|`-separated text with `void` for an empty cell. A `behavior` miss names the harness entries that hold the words, each with the lookup that prints it. The last row is the source: sync date, `freshness` and revisions.
- `freshness` is `stale` when the installed Studio release differs from the synced one, or when the sync is over 7 days old and a release is unknown.
- Records carry `house` facts from `tools/api_dump/house_overlay.txt` and the `unit` the Creator Docs state. `access` and `doc` print the same notes and reference lines for the members they name.

## check

`src/checks.rs` / `tools/<family>/` · R / S · Check Studio scripts, the project and the harness.

| Cmd | Effect |
|---|---|
| `harness check project [<studio>]` | Check the manifest, guidance files, Markdown links, index drift, script files outside Studio, harness module headers and types, and each open mapped place's tree and packages |
| `harness check studio <studio> --path <instance path>... [--only <families>]` | Report type errors, lints and rule findings, one row per script and per new finding |
| `… --summary` / `… --json [--new-only]` | Leave out the finding rows / print the report as JSON, with only the findings the session added |
| `… <studio> --invariants <json\|file\|->` | Check run mode, `Enabled` and property values, descendant counts and absent names without reading scripts |
| `harness check style [--fix] <studio> --path <instance path>...` | Run the style family, and with `--fix` apply its repairs in one commit |
| `harness check harness [--list] [--case <match>]` | Run matching regression cases |

| Family | Rules | Checks |
|---|---|---|
| `correctness` | `tools/deny_scan/rules/` | Luau and engine mistakes, parallel and profile flow, literal codec widths and ranges |
| `replication` | `tools/replication_audit/rules/` | Replication and remote usage |
| `style` | `tools/style_assess/rules/` | Layout, statements, naming, and exact function copies across the place (WRIT20) |
| `performance` | `tools/perf_audit/rules/` | Per-frame and loop cost patterns, parallel writes and profiler misuse |
| `modules` | `tools/module_audit/rules/` | Harness module headers (WRIT66) and typed public functions (WRIT67, WRIT68) |

- `check studio` defaults to `correctness`, `replication`, `style` and `performance`. Style needs the API globals cache.
- A `--path` that names a container checks every script under it. WRIT20 leaves out other scripts that do not parse and names them in a note.
- Each rule is the file `<ID>.luau` in its family's folder. A finding prints its rule ID, subject and remedy, and a style remedy names its `style.md` anchor.
- Against the session baseline, a finding on an unchanged line is old. Only new errors block. WRIT49, WRIT52–WRIT57, WRIT59–WRIT63, WRIT68 and every `performance` rule but OPT24 and OPT25 advise and leave the exit status at 0.
- A script's status is `blocked`, `missing`, `unrun` (types not checked), `unavailable` (a family could not run) or `clear`. The first three exit 2. The last line says whether types were checked.
- `check project` notes `harness-package|STALE` with the push command when a place's `TestSupport` differs from the harness's.
- `check project` ends with `project-gate|READY|…`, or with `project-gate|FAILED|errors=<n>` and exit 2. It rejects `*.lua`, `*.luau`, `*.rbxm(x)`, `*.rbxl(x)` and JSON instance maps outside `rblx-harness` and dot folders.
- `--invariants` takes a JSON object. Its keys, all optional: `mode`, `enabled` (path to boolean), `counts` (`path`, optional `class`, and `equals`, `min` or `max`), `absent` (paths), `properties` (path to an object of expected values) and `absent_names` (names, or `{"name", "under"}`).
- A `properties` path is an instance path, or `settings/<Name>` for a Studio settings object. An enum value is its item name, an instance value its path, and other engine types their text, such as `"0, 5, 0"`.

## types and data

`src/types.rs` / `tools/data_write/` / `tools/data_shape_diff/` · R / S · Apply type and PlayerData edits in one Studio batch.

| Cmd | Effect |
|---|---|
| `harness types write --request <json\|-> <studio>` | Create, update, move or delete types and paired data in one batch |
| `… --request-file <file> <studio>` | Read the request from a project file |
| `harness data-write <Key.Path> --default <literal> --dev <literal> <studio>` | Write one paired PlayerData default and development value |

- A request is an operations array, or an object that holds one:

```json
{"operations": [
  {"scope": "public", "action": "create", "owner": "Inventory", "type_name": "Item",
   "declaration": "export type Item = { count: number }"},
  {"scope": "data", "action": "update", "owner": "Inventory", "field_path": "Capacity",
   "default_value": "20", "development_value": "100"}]}
```

- Type scopes are `public`, `service` and `controller`. Each operation needs `owner` and `type_name`; create and update need one declaration. Export public declarations and keep the others local.
- `place` and `module` select a place and a child module. A move needs `from` with the source scope, owner, module and place.
- A `data` operation needs `owner` and `field_path`, and Luau literals in `default_value` and `development_value` unless it deletes.
- Data goes to the module that `player_data` in `manifest.json` names by instance path, or to `ServerScriptService/Services/PlayerData`. Both writers check a changed default against the current shape first.
- After a commit, TYPE1 asks the place's language server for errors in the written scripts and restores them on an error.

## lsp

`src/lsp.rs` / `tools/luau-lsp/` · R / S · Keep a copy of each place's scripts and one luau-lsp per place, for the `lsp_*` and script tools.

| Cmd | Effect |
|---|---|
| `harness lsp serve [--idle-seconds <n>]` | Start the project broker; session start and the MCP server start it |
| `… status` | Report each place's port, plugin state and open documents |
| `… stop` | Stop the broker and its servers |
| `… query <diagnostics\|symbols\|navigate\|inspect\|edit\|search> [--args <json>]` | Run one `lsp_*` tool or `search_scripts` from the shell |

- One server runs per AGENTS.md `## places` entry, on port `20000 + PlaceId % 12768`. The [luau-lsp Studio build](tools/luau-lsp/README.md) and its companion plugin connect it to Studio.
- The broker answers from the text the script editor shows and lists open drafts under `drafts`. Writes still check the stored source.
- `place-not-connected` names the port when no open Studio has the place; `ambiguous-studio` means several do. Sibling scripts with one name are `ambiguous` and stay closed, as do scripts that are not UTF-8.
- While the place plays, answers come from the last Edit snapshot and read `play-mode-stale`. Edits are refused until the playtest stops.
- A broker started by an older harness answers `unknown-tool`: run `harness lsp stop` and retry.

## inspect and coord

`src/offline.rs` / `src/coord.rs` / `src/session.rs` · R / S · Show diffs and session usage, and reserve write scopes across agents and worktrees.

| Cmd | Effect |
|---|---|
| `harness inspect diff --path <path>... [--overlap]` | Show staged, unstaged, deleted and untracked files; with `--overlap`, compare them across local worktrees |
| `… --left <x> --right <y> [--tokens]` | Compare two project files or Git blobs (`<rev>:<path>`) by lines or Luau tokens |
| `… --studio [--place <name>] [--key <owner>]` | Compare a place's scripts with the baseline taken at session start or `coord begin` |
| `… --studio --drafts [--place <name>] [--path <instance path>]...` | Compare uncommitted editor drafts with stored source |
| `harness inspect session --project <project> --output <stem>` | Write a local session audit |
| `harness coord begin --owner <id> --path <path>... [--parent <id>]` | Reserve file scopes and return a lease token |
| `… --owner <id> --place-id <id> --instance <path>...` | Reserve instance-path scopes in a Studio place |
| `… --owner <id> --drive [--wait <s>]` | Reserve the Studio drive lease `studio:#drive`, or wait in line for it |
| `harness coord check [--owner <id> --lease <n>] [--path <path>] [--overlap]` | Validate and renew a lease, or list owners and compare worktrees |
| `harness coord end --owner <id> --lease <n>` | Release a lease |

- A preview holds at most 12,000 source characters. `preview_complete=false` means read narrower before claiming a full review.
- Overlap states are `clear`, shared-file `overlap`, textual `conflict` and missing-coverage `unknown`. The last two exit 2. A clean merge does not prove compatible behavior.
- Studio scopes are stored as `studio:<PlaceId>/<instance path>` and conflict across every project that names the PlaceId.
- One agent drives Studio at a time. The drive lease holds within one lease store: a Git repository with its worktrees, or one project outside Git.
- A Studio baseline lives in the broker's memory: one per session, and one per `coord begin` owner that holds Studio scopes.
- The session audit estimates visible payload apart from recorded usage. Neither measures savings.

## source and reload

`src/studio.rs` / `src/studio/reload.rs` / `tools/hot_reload/` · R / S · Read source digests, run drafts, persist accepted source, and patch, call, probe and watch live modules in a playtest.

| Cmd | Effect |
|---|---|
| `harness studio source snapshot --side <side> --path <json>... [<studio>]` | Return the stored and editor digests of each script, never its text; list the paths it did not find under `Missing` and exit 2 |
| `… run --path <json> --method\|--function <name> [--args <json\|->] <studio>` | Call a module function from current editor text in stopped Edit |
| `… persist <studio> --path <json> --expected-digest <digest> --source <text\|-> \| --pairs <json\|->` | Write accepted source in one commit and return its check result |
| `harness studio reload bootstrap --side <side> --session <id> [<studio>]` | Create the bridge in a running `Server` or `Client` and wait until it is `Ready` |
| `… status [--path <json>]` | Report the bridge, or one patch target |
| `… patch --path <json> --source <text\|-> --expected-digest <digest> --revision <n> --audited` | Replace a flat export table |
| `… patch --mode singleton --pairs <json\|->` | Rebind a singleton's changed functions from find-and-replace pairs and keep its state |
| `… undo --path <json> --revision <n>` | Undo a target's last patch |
| `… invoke --path <json> --method\|--function <name> [--args <json\|->]` | Call a function on the live module and return its values |
| `… invoke --request <id>` | Collect a call that was still running |
| `… run --file <path>... [--config <json\|->]` | Run your own Luau files in the bridge's VM |
| `… gui [--filter <text>]` | List the client's clickable GUI objects and where to click them |
| `… watch --path <json> [--signal <name>...] [--property <name>...] [--attribute <name>...]` | Record signals and changes of an instance |
| `… watch [--since <n>] [--stop]` | Read the record, and with `--stop` disconnect first |

- Every `reload` action takes `--side`, `--session` and `<studio>`. Without `<studio>`, `reload`, `snapshot` and `source run` print their Luau for the connector.
- Digests read `fnv1a32:<hex>:<length>`. `persist` and `patch` refuse unless the stored source still has `--expected-digest` and no differing editor draft is open. A `persist` commit stands whatever its checks find.
- `source run` loads the module and every module it requires from editor text, so it sees drafts that a connector `require` misses. `reload invoke` and `reload run` reach a playtest's live modules.
- A `--pairs` find must match exactly once. One patch or undo runs at a time per bridge, and `undo` restores one patch per target.

## sessions and screen

`src/studio_session.rs` / `src/studio_link/screen.rs` · R / S · Run test sessions, address Studio windows by tag, and see and click Studio through its connector.

| Cmd | Effect |
|---|---|
| `harness studio sessions [--end <edit tag>]` | List the living Studio windows with their tags; stop one Edit's test processes |
| `harness studio session start --tag <edit tag> --clients <0–8> [--enable <LIVE name>]` | Start a test with that LIVE pair, or with none, and wait for every player |
| `… keepalive <tag> [--for <s>]` | Poke each window of a running test until it ends |
| `… network <tag> [--delay <ms>] [--jitter <ms>] [--loss <percent>] \| --reset` | Set, read or restore the clients' network conditions and wait for the ping to settle |
| `… end --tag <edit tag>` | End the test, reset its network conditions and restore the recorded `Enabled` flags |
| `harness studio wait <tag> --path <path> --timeout <s> [--attribute <name>]` | Wait until the attribute, by default `Done`, is set in every window |
| `harness studio boot [--place <name>]` | Check a place's types, then playtest it and report boot errors |
| `harness studio window --tag <tag> --size <W>x<H>` | Resize the window a tag names (macOS) |
| `harness studio screen state` | Print `locked` or `unlocked` (macOS) |
| `… capture --studio-id <id> --side <Client\|Edit> \| --window <name> --out <file>` | Save one picture of a view, or of an open built-in window |
| `… click --studio-id <id> --side Client --path <path> \| --x <n> --y <n>` | Left-click a running client's view |
| `… click --studio-id <id> --window <name> --x <n> --y <n>` | Left-click in an open built-in window |
| `… press --studio-id <id> --side Client --key <KeyCode>` | Press and release one key in a running client |

- A tag such as `client-M4XD` names one Studio process until it ends. Tags live in the broker's memory, so a restarted broker issues new ones.
- An Edit tag stands for the test it runs: its server, or with `--side Client` every client.
- A LIVE pair is one server Script and at most one client script named `LIVE.<Name>`. `start` enables the named pair, disables every other LIVE script and records the flags in `.harness/sessions/<studio id>.json`.
- `start` and screen input take the [drive lease](#inspect-and-coord) and refuse while another agent holds it; `start --wait <s>` waits in line. `keepalive` and `wait` renew it, and `end` releases it.
- A start restores and removes the record of a test that is gone and reports it as `recovered`. `signed-out` means the Studio sign-in lapsed: the developer signs in again.
- `end` returns once the test's processes have exited. It names LIVE scripts that were on before the test in `left_on`; `end --live-off` turns them off, with or without a session.
- `screen` works with Studio in the background and wakes the display first. Under a password lock, captures work and each key press takes about 5 s: allow for it in timeouts and read the effect back.
- Real screen only, named in `needs_real_screen`: a test server's view, input to the Edit view, typing in a window, native windows such as Properties and Output, and dialogs.
- `--window` refuses windows that show script text, installed plugins' windows and, during Play, windows the Edit datamodel owns.

## output and artifact

`src/buffer.rs` / `src/studio_session/` · R / S · Collect console output, test buffers and attributes from Studio windows.

| Cmd | Effect |
|---|---|
| `harness studio output <studio> --side <side> --script <name> --run <id> --wait <seconds>` | Collect and decode one complete test buffer |
| `… <tag> --out <folder>` | Save each window's console text |
| `harness studio artifact <studio> --driver <path> --run <id> --out <file>` | Collect a TestSupport artifact to a file |
| `… <tag> --path <path> --attribute <name>... \| --all --out <folder>` | Save named attributes of an instance, or all of them, from each window |

- `output` reads Studio's log without Play or Luau execution. `--input <log>` reads a saved log. To decode a saved file, call `test_decode` or `test_compare`: they take a log, a console snapshot or a saved `output` result.
- Stopped Edit is not a server, so the Jest driver prints CLIENT records there. A side mismatch names the side to collect.
- Under `--out <folder>` each window gets its own folder: `server`, `client-<player>` or `edit`. It holds `console.log`, one `<instance path>/<attribute>.json` or `.txt` per text value, and `index.json` with every value's type, length, digest and file.
- A console keeps only its last 20,000 characters. A window that reaches that reads `truncated`: get the lost lines from Studio's own log file with `output --input <log>`. A test without clients runs in the Edit window, whose console may start with lines of earlier runs.

## test support

`shared/test_support/` · S · Drive and measure tests in Studio.

| Cmd | Effect |
|---|---|
| `harness scaffold module --test <Mode>.<Name> --place <Place> --studio-id <id> [--side <server\|client>]` | Create a disabled test driver, or for `LIVE` a server and client pair, and push `TestSupport` when absent |
| `require(TestSupport.JestDriver).Start(roots, { runId, testPathPattern?, testNamePattern?, drafts? })` | Start matching Jest Roblox 3.21.0 specs in stopped Edit in a spawned thread and return the run ID at once |
| `… .RunAsync(roots, options)` | Run them in the calling thread and return the result |
| `Runner.RunAsync(driver, spec)` | Run one spec; `spec.subjects` lists modules whose digests and compiler directives the run records |
| `Runner.RunAsync(runId, spec)` | Run a spec from any caller under a run ID, with no driver script in the place |
| `context:metric(method, workload, kind, thresholdMs, operations?)` · `context:measure(metric, callback)` | Time a workload; with `operations` per observation, comparisons add nanoseconds per operation |
| `context:series(id, limit)` · `context:sample(series, value, index?, detail?)` | Keep the worst sample of a quantity and check it once against `limit` |
| `context:within(id, actual, expected, limit, index?, detail?)` | Check one value; `index` and `detail` print on failure |
| `context:case(id, { frameRate?, tolerance? }, body)` | Run a case, record its rates and gate it on frame rate: frames drawn on a playtest client, `Heartbeat` elsewhere; returns `pass`, `fail` or `unrun` |
| `PeerTiming.new()` · `Stamp` · `Observe` · `Summary` | Time events between server and clients on the server clock; `Publish` and `Watch` carry stamps in attributes |
| `RemoteCensus.new([limit])` · `Size` · `Record` · `Report` | Count sends, sends per second, peak, mean and p95 bytes per remote; flag unreliable sends over `limit` (default 900 B). `Size` estimates plain numbers at 9 B each |
| `PeerTiming` and `RemoteCensus` `Check(…, context, …)` | Turn their results into Runner checks |

- Push the Jest packages and `TestSupport` with `harness packages push Jest <studio>`. Each root holds a `jest.config` ModuleScript. `drafts = true` runs specs and the modules they require from editor text.
- Use each `runId` once. Collect a Jest run with `harness studio output --wait` under the script name `JestDriver`. A filter that runs no test reports `unrun`.
- A run records the source digests of its specs, driver and subjects. A decode reports it `stale` when one differs from Studio.
- A run without a driver keeps `Progress`, `Error` and `Done` on the folder `ServerStorage/HarnessRun_<runId>`, or under `ReplicatedStorage` on a playtest client, and removes it after collection. Set `Collected` to end the collection wait.
- A case with `frameRate` needs `tolerance`. Outside it the case is `unrun` and the run cannot pass. A run holds at most 64 cases, not nested, and 64 open series.
- LIVE drivers run only in a playtest, after `RunId` is set on them.

## studio tree

`src/studio_tree.rs` / `src/organize.rs` · R / S · Map and build places, copy and restore instances, carry models and prune attributes.

| Cmd | Effect |
|---|---|
| `harness studio map <Name> [<studio>]` | Record the open Studio's PlaceId under `<Name>` in the AGENTS.md `## places` block |
| `harness studio organize --place <Name> [<studio>]` | Commit missing folders, entry scripts, frames and attributes once, then push the manifest's harness assets |
| `harness studio backup <path>... --label <text> <studio>` | Clone instances into `ServerStorage/HarnessBackups/<label>` |
| `harness studio checkpoint save --label <text> --path <path>... <studio>` | Save a checkpoint in the same storage |
| `… compare\|restore --label <text> <studio>` | Compare live scripts with a checkpoint by digest, or write its changed and deleted scripts back in one commit |
| `harness studio models pull <path> --out <file.rbxm> <studio>` | Save a script-free instance as `.rbxm` in a dot folder |
| `… push <file.rbxm> --parent <path> [--replace] <studio>` | Insert a script-free `.rbxm` |
| `harness studio attributes audit --path <path>... <studio>` | Count attribute names under roots and say which ones scripts quote |
| `… remove --unread --path <path>... [--keep <name>] <studio>` | Remove the names no script quotes |
| `harness studio census [<studio>]` | Scan the place's own scripts for `:Destroy()` and `:Clone()` on large models |
| `harness studio clean [--delete]` | Find leftover test rigs in the open mapped place, and with `--delete` remove them |

- `organize` marks shared folders `HarnessManaged=true` and place folders `HarnessPlace=<Name>`. Present instances keep their text, and a rerun changes nothing.
- A backup folder carries `HarnessBackup=true` and each copy `HarnessSource=<path>`. Backups stay in the place until you delete them, and an existing label is refused.
- `restore` leaves scripts added since the checkpoint and lists them.
- `remove` keeps `Harness*` and `RBX*` names, and refuses while a script calls `GetAttributes()`.

## packages

`src/transfer.rs` / `src/packages.rs` · R / S · Carry harness packages into Studio, and record and check the game's Roblox Packages.

| Cmd | Effect |
|---|---|
| `harness packages list` | Print each package name, source path and default parent, then the `Jest` set |
| `… push <name\|Jest\|--all> <studio> [--parent <path>] [--replace]` | Build the package in memory, send it, check digests and parent it |
| `… push [<name>] --git <rev>:<dir> --parent <path> <studio>` | Push a folder or script as committed at `<rev>` in the project's repository |
| `… remove <name\|Jest\|--all> <studio> [--parent <path>]` | Remove roots that carry the `HarnessPackage` attribute, in one undo step |
| `… record --place <Name> [<studio>] [--replace-id]` | Store each package root's `PackageId`, `VersionNumber` and content digest in `manifest.json` `packages` |
| `… status [--place <Name> \| --all] [<studio>]` | Compare each open mapped place's package roots with the manifest and name the Studio step that fixes each |

- Units are the children of `packages/<Service>/<Container>/`, files directly under a service, and `TestSupport` from `shared/test_support`. Pass a path such as `ReplicatedStorage/Packages/MicroProfiler` when names repeat.
- `Jest` is the set `_Index`, `jest`, `JestGlobals`, `jest.config` and `TestSupport`. Names are case-sensitive.
- `X.luau` becomes a ModuleScript, `X.server.luau` a Script and `X.client.luau` a LocalScript. A folder becomes a Folder, or the script its `init*.luau` file names. `*.model.json` carries `className`, `name` and `children` only.
- A pushed root carries `HarnessPackage` and `HarnessRevision`, and each script `HarnessDigest`. A push whose reply is lost has an unknown outcome: inspect the target before retrying.
- Roblox Package roots P1–P8 are `ReplicatedStorage.{Packages,Modules,Types}`, `ServerScriptService.{Services,Modules,Server}` and `StarterPlayer.StarterPlayerScripts.{Controllers,Client}`.
- A root is `current`, `missing` (absent, or no `PackageLink`), `foreign` (another `PackageId`), `behind`, `ahead`, `changed` (unpublished edits) or `place-code-in-package`. `check project` errors on `missing`, `behind`, `foreign` and `place-code-in-package`.
- The harness never publishes a package version, writes `AutoUpdate` or `Status`, or moves a `PackageLink`. Those steps print as `packages-step|…` for the developer. Run `record` after each Convert or Publish.

## profile

`tools/profile/` / `src/profile.rs` / `packages/ReplicatedStorage/Packages/MicroProfiler/` · R / S · Capture profiling evidence in Studio and read saved captures.

| Cmd | Effect |
|---|---|
| `harness profile luau --emit-harness <server\|client\|both> [--seconds <n>] [--frequency <hz>]` | Print Script Profiler capture Luau |
| `require(ReplicatedStorage.Packages.MicroProfiler)` | Capture and decode MicroProfiler windows in the selected datamodel |

- The `Live profiling` MCP tools capture a window or sample Stats, and save under `.harness/captures/`. The `Saved profiles` tools read frames, call paths, hotspots, memory and engine scope labels from saved files.
- `harness packages push MicroProfiler <studio>` pushes the package. `studio organize` pushes it when the manifest selects the `packages` asset.
- The place's `TestSupport` picks a runner window's worst frames, so push it again after the harness changes it.
- The [vendored scope reference](tools/frame_census/reference/ALL-SCOPES.md) explains engine scope labels.
