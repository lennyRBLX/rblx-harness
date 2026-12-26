## Roblox work

- Scripts live in Studio places and Roblox Packages. Edit them in stopped Edit of a cloud-saved place. Studio drafts persist until committed or discarded, and a stale draft can block writes; if a write is refused, check for a draft first. Never write script text to a file, cache, log, report or note; describe changes in prose by instance path and line.
- If the session-start check reports a blocker, pass it on as is. Map a place with `harness studio map NAME` once the developer confirms the name.
- When a label fits one item, act and name it. Ask when it fits several or none, or a note is unclear. A role name means the existing module. Keep names unless asked.
- Record systems the game lacks in `manifest.json` `out_of_scope`; setup lists them under `## project`. Leave them out of designs and ports.
- One agent drives Studio at a time. Use the user's chosen environment. Iterate in a playtest; make lasting writes in stopped Edit. Close playtests this session started, or that no other agent holds, without asking.
- Studio file and publish dialogs are the user's steps. Give the exact menu, selection, folder and name.
- Ask before deleting instances the user didn't name. Delete through a recorded change. Claim undo only when it is true.
- Before you measure how the engine behaves, run `harness api behavior` with each member, signal or topic in the question, and run it again after a compaction. Measure only what the answer leaves open, and name that part in the question.
- Keep the caller, phase, restrictions and revision with each engine fact, and the side, device and compile mode with each timing.
- <a name="reporting"></a>Report checks as passed, failed, reused, unrun or skipped. A blocked check counts as failed. Fix blocking findings in new or changed scripts, even when template code has the same debt.
- When a run finishes, write its method, IDs, results and environment limits, such as an fps cap, to a notes or JSON file. Investigate those limits only when asked.
- Reuse evidence until its inputs change; then rerun only what they affect. Pass exact paths, APIs, literals and open questions on.

## Writing

- Keep docs short. Use plain words and drop filler.
- Store each rule once and link to it.
- Reference lists hold facts only, with no advice.
- Leave skill names, hashes and mentions of these rules out of project docs.
- Make plans ready to act on.
- Put version-specific logic in its own doc, linked from always-loaded memory, so it can go once the version ships.

## Tools

- Put tools under `.tools/`: Write non-Luau tools in Rust. Extend a tool before adding one.
- List each tool in root `TOOLS.md`: `## <name>`, a `` `path` · access · purpose. `` line, a `| Cmd | Effect |` table, then bullets only for facts that `--help` and the tool's schema leave out. Merge tools that share a command family into one entry.
- Start each harness module with a one-sentence header (WRIT66). Type each public function's parameters and return (WRIT67) and give it a one-line doc comment.
- After a tool changes, run `harness docs tools`. `harness check project` reports drift.

## Modules

- Give each module one job. Keep gameplay, public, network and plugin-facing contracts intact.
- Put behavior in singleton modules, data in plain tables and game objects in Instances. Skip custom classes and per-entity method tables.
- Add a child module only for a distinct subsystem, a substantial algorithm or an execution boundary. It owns its state, resources and lifecycle. Length and tidiness alone are no reason to split.
- Parents expose public APIs and start children. Skip other forwarding layers and context objects.
- Expose only the methods callers need.
- Put server-only enums in `ServerScriptService.Modules.Enums`, the rest in `ReplicatedStorage.Modules.Enums`.
- Edit the `Server` and `Client` entry scripts only when asked.
