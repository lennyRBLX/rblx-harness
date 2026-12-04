## Roblox work

- Scripts live in Studio places and Roblox Packages. Edit them in stopped Edit of a cloud-saved place. Never write script text to a file, cache or log.
- If the session-start check reports a blocker, pass it on as is. Map a place with `harness studio map NAME` once the developer confirms the name.
- Ask which item a label names before acting on it.
- One agent drives Studio at a time. Use the user's chosen environment. Iterate in a playtest; make lasting writes in stopped Edit.
- Keep the caller, phase, restrictions and revision with each engine fact.
- <a name="reporting"></a>Report checks as passed, failed, reused, unrun or skipped.
- Reuse evidence until its inputs change; then rerun only what they affect. Pass exact paths, APIs, literals and open questions on.

## Writing

- Keep docs short. Use plain words and drop filler.
- Store each rule once and link to it.
- Leave skill names, hashes and mentions of these rules out of project docs.
- Make plans ready to act on.
- Put version-specific logic in its own doc, linked from always-loaded memory, so it can go once the version ships.

## Tools

- Put tools under `.tools/`: Write non-Luau tools in Rust. Extend a tool before adding one.
- List each tool in root `TOOLS.md`: `## <name>`, a `` `path` · access · purpose. `` line, a `| Cmd | Effect |` table, then flag and limit bullets.
- Start each harness module with a one-sentence header (WRIT66). Type each public function's parameters and return (WRIT67) and give it a one-line doc comment.
- After a tool changes, run `harness docs tools`. `harness check project` reports drift.

## Modules

- Give each module one job. Keep gameplay, public and network contracts intact.
- Put behavior in singleton modules, data in plain tables and game objects in Instances. Skip custom classes and per-entity method tables.
- Add a child module only for a distinct subsystem, a substantial algorithm or an execution boundary. It owns its state, resources and lifecycle. Length and tidiness alone are no reason to split.
- Parents expose public APIs and start children. Skip other forwarding layers and context objects.
- Expose only the methods callers need.
- Put server-only enums in `ServerScriptService.Modules.Enums`, the rest in `ReplicatedStorage.Modules.Enums`.
- Edit the `Server` and `Client` entry scripts only when asked.
