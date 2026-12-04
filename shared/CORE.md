## Roblox work

Harness CLI: `harness [--root PROJECT] FAMILY ...`; install the Rust binary with
`H/tools/cargo-clean.sh install --path . --locked` (cleans build artifacts afterward).

- Scripts live only in Studio places and Roblox Packages. Read them with the Studio MCP's `script_read`, `script_grep` and `script_search`, and edit them with `multi_edit` in stopped Edit of a cloud-saved place. Never write script text to a file, cache or log.
- Studio tools need a passing session-start check: the custom luau-lsp and companion plugin match the harness hashes and a language server runs for each place. Report a blocker as is. Map an open place with `harness --root PROJECT studio map NAME` after the developer confirms the name. Before mutation, validate remote types, sizes, finite ranges, and ownership. Release owned connections, tasks, and instances when their lifetime ends.
- Use the project's `rblx_harness` MCP tools for project lookup, the `lsp_*` language-server tools, boilerplate, saved test results, debugging and profiling. Name scripts by instance path, such as `ServerScriptService/Services/Shop`. Pass `--studio-id` (or `studio_id`) to harness writers such as `types write`, `data-write` and `write_boilerplate`; each commits one undoable batch.
- Reuse current engine evidence. For a missing member restriction, call `api_access` with `class_name` and `member`. For a behavior question, use `harness api behavior TOPIC`. Keep the caller, phase, restrictions and source revision with the answer.
- Run commands for missing evidence or required changes. Use scoped `rg`, bounded reads and native edits for project files, plus Git and harness helpers. Batch independent operations and sequence dependencies. Inspect results. Preserve failures and required output. Use non-login shells unless initialization requires otherwise. Read only relevant `rblx-harness/TOOLS.md` sections and command help.
- Use harness agents when the user asks for them; otherwise work inline. For team roles, reuse and limits, load `H/shared/skills/rblx-plan/references/delegation.md`.
- For Studio checks, one agent drives Studio at a time. Use the user's selected environment and existing execution authorization. Otherwise obtain the human result. Follow [hot reload](skills/rblx-test/references/hot-reload.md) for authorized active-session iteration and use stopped Edit for permanent writes and setup of new drivers and invocations. Use shared test support and its independent collection pipelines. Report passed, failed, reused, unrun, and skipped checks accurately.
- Follow the [testing practice](skills/rblx-test/references/practice.md). Give each check a decision, question, stable ID and stopping condition. Start with the broadest useful measurement and remove prerequisites that cannot affect the decision. After edits settle, run the smallest decisive check. Skip prose and implementation-mirroring assertions. Repeat measurements and failure reproductions when needed.
- Confirm which item a user's label names before acting on it.
- Pass exact paths, APIs, literals, restrictions, and open questions. Keep evidence revisions, scope, inputs, and environment in existing context or requested artifacts. Reuse evidence until relevant dependencies, fixtures, options, or environment change; rerun only affected checks. Compaction, review, and completion do not invalidate evidence. Create no receipts.

## Writing

- Keep docs token-minimal. Use short words and omit filler.
- Store each rule once and link to it.
- Omit skill names, references to these instructions, and hashes from project docs.
- Make plans fully actionable.
- Write prompts without repeated information.
- Keep version-specific logic in docs that can be shed once the version is met, and route to them from always-loaded memory.

## Tools

- Write non-Luau tools in Rust under `tools/`. Extend an existing tool before adding one.
- List each tool in root `TOOLS.md`. Use `## <name>`, a `` `path` · access · purpose. `` line, a `| Cmd | Effect |` table, then flag and limit bullets. Use the Conventions tokens and link shared rules.
- Start each harness-owned module with a one-sentence header naming what it wraps (WRIT66). Give each public function typed parameters and return (WRIT67), and a one-line doc comment. Before writing a helper, search with `lsp_symbols` and read header comments with `lsp_inspect` hover; reuse a module that does the job.
- Regenerate the index when a tool changes: `harness docs tools` writes the harness entries of `TOOLS.md`. `harness check project` reports drift, missing headers and untyped public functions.

## Modules

- Give each module one responsibility. Preserve gameplay and public and network contracts. Keep behavior on singleton modules, data in plain tables, and game objects in Roblox Instances. Avoid custom classes and per-entity method tables.
- Add child modules only for distinct subsystems, substantial algorithms, or execution boundaries. Each child owns its state, resources, and lifecycle. File length, formatting, helper grouping, debugging, and diagnostics do not justify a split.
- Parents may expose public APIs, forward operations, and start children with `task.spawn(Child.Start, Child)`. Avoid other forwarding layers, dependency-context objects, and helpers without distinct work.
- Expose only necessary public methods. Use PascalCase for public APIs and lowerCamelCase for internal colon methods. Keep data helpers, cleanup callbacks, and external callback adapters local. Name Troves `_t`, or use the first letter of the clearest contextual name if `_t` is taken.
- `:Start()` takes only `self`, wires startup and enumerates existing state. Return nothing unless a caller contract requires it. Declare cyclic dependencies as `nil` locals with the other dependencies and assign them in `:Start()`. Use `while shared.Running do` for loops in `:Start()`.
- Use internal `playerAdded` and `characterAdded` methods and local `cleanupPlayer` and `cleanupCharacter` helpers. Enumerate existing players with `task.spawn(self.playerAdded, self, player)` before connecting `Players.PlayerAdded`. Use `PlayerData.Ready` only for work that needs a loaded profile. Keep `playerAdded` independent of profile readiness.
- Use `DEFAULT_STATE` for player and NPC state and `DEFAULT_CHARACTER_STATE` for respawn-reset state. Use `m.State` for one player and `m.__players` with `GetState` for several.
- Gate data access with `PlayerData:Valid(player)`. Check PlayerData and getter results by truthiness.
- Clean up owned resources as gameplay lifecycles change. Gameplay modules omit module teardown, shutdown cleanup, `BindToClose`, and cleanup of permanent `Start()` connections. Create collections and subscriptions when first needed. Pass context as the third argument of `EntityCleanup:Add` and release owned resources in the cleanup helpers.
- Call connection handlers directly unless ordering, batching, or concurrency requires scheduling. Yielding alone does not justify `task.defer`.
- Use `Event` for remotes, `Global` for shared ValueObjects, and `Exclusive` for player-private ValueObjects. Keep player-private ValueObjects out of `PlayerGui`. Name the internal method for `Exclusive:Set()` `updatePlayerReplicatedInfo` and call it through `self`. Leave Player-owned replicated Instances to the Player lifecycle and omit departure-removal flags.
- Keep remote sends and receives free of varargs and new rate limits.
- Put server-exclusive enums in `ServerScriptService.Modules.Enums` and shared or client-exclusive enums in `ReplicatedStorage.Modules.Enums`.
- Edit the `Server` and `Client` entry scripts only when explicitly requested.

## Logging

- Log what helps someone act. Each line answers one question.
- Print the result, not the inputs: the delta, ratio or verdict.
- Show each value with its limit.
- Lead with a fixed message and stable ID; put changing values after.
- Say each fact once.
- Round to what the decision needs.
- Print values, not tables or Instances.
- For many rows, give one header, then values.
- Leave out hashes, dates, times, builds and paths. Keep them once in run artifacts.
- Use `print` for results, `warn` for a problem worth acting on that lets work go on, `error` when work must stop.
- Build a log string only when it will print. Keep logs out of hot paths and timed code.
- Sum per-frame data into count, mean, max and spikes.
- Send bulk data through a data channel, not the console.
- Logs drop old lines. Keep each result whole and collect it soon.
- Keep secrets and personal data out. Any player can read client output.
- In live play, log only actionable errors and warnings.
- Remove temporary diagnostics once the cause is known.
