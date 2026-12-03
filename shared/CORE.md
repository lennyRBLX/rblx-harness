## Roblox work

Harness CLI: `harness [--root PROJECT] FAMILY ...`; install the Rust binary with
`H/tools/cargo-clean.sh install --path . --locked` (cleans build artifacts afterward).

- Before development, register the project with `harness --root PROJECT argon ensure`. Argon opens a server only after Studio MCP verifies exactly one mapped PlaceId; if unmatched, ask the developer for the project mapping and run `harness --root PROJECT argon map NAME PLACE_ID` in the same session.
- Use Argon-resolved source for project behavior. Before mutation, validate remote types, sizes, finite ranges, and ownership. Release owned connections, tasks, and instances when their lifetime ends.
- Use the project's `rblx_harness` MCP tools for project and Luau lookup, source spans, boilerplate, type checks, saved test results, debugging and profiling. Pass paths relative to the registered project root. Use `harness --root PROJECT types write` for coordinated data and type edits.
- Reuse current engine evidence. For a missing member restriction, call `api_access` with `class_name` and `member`. For a behavior question, use `harness api behavior TOPIC`. Keep the caller, phase, restrictions and source revision with the answer.
- Run commands for missing evidence or required changes. Use scoped `rg`, bounded reads, native edits, Git, and harness helpers. Batch independent operations and sequence dependencies. Inspect results. Preserve failures and required output. Use non-login shells unless initialization requires otherwise. Read only relevant `rblx-harness/TOOLS.md` sections and command help.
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
- `PACKAGES.md` indexes shared modules and public types, one line each. Start each harness-owned module with a one-sentence header naming what it wraps. Give each public function typed parameters and return, and a one-line doc comment. Before writing a helper, check `PACKAGES.md` and search with `find_function`; reuse a module that does the job.
- Regenerate the indexes when a tool or module changes: `harness docs tools` writes the harness entries of `TOOLS.md` and `harness docs packages` writes `PACKAGES.md`. `harness check project` reports drift, missing headers and untyped public functions.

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
- Put server-exclusive enums in `shared/src/ServerScriptService/Modules/Enums.luau` and shared or client-exclusive enums in `shared/src/ReplicatedStorage/Modules/Enums.luau`.
- Edit `Server.server.luau` and `Client.client.luau` only when explicitly requested.
- Keep actionable errors and warnings. Remove routine diagnostic prints and redundant diagnostics.
