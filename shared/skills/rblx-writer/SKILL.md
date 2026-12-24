---
name: rblx-writer
description: Write or change Roblox Luau gameplay, services, controllers, and plugin logic. Route GUI behavior to rblx-gui.
---

# Roblox implementation

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

Before writing a helper, search with `lsp_symbols` (kind `workspace`) by the names the job suggests, and read header and doc comments with `lsp_inspect` hover before reading source. Reuse a module that does the job; a duplicate is a review finding. Locate Luau declarations with `lsp_symbols`, follow them with `lsp_navigate` and find other text across the place with `search_scripts`. Inspect owners and callers. Reuse same-side math, helpers, APIs and packages (WRIT20). Edit existing scripts with `edit_script` in stopped Edit, and follow the [rename rule](references/luau.md#renames). Use `write_boilerplate` with `studio_id` for a new script or module, and `types write --studio-id` for coordinated data and public type edits. Follow the [source style](references/style.md).

| Change | Guidance |
|---|---|
| Engine access and behavior | [Engine evidence](references/engine.md) |
| Humanoid movement, character animation, IK, rigs and sounds | [Characters](references/characters.md) |
| Rig pose, scale or hierarchy, clothing, materials, highlights, editable visuals | [FastCluster authoring](../rblx-optimize/references/fast-clusters.md#author-rendered-rigs) |
| Hot paths, high-volume data, performance | [Optimization](../rblx-optimize/SKILL.md) |
| Luau lookup, templates and type diagnostics | [Project tools](references/luau.md#project-tools) |
| Types, collections, text | [Language behavior](references/luau.md#language-behavior) |
| Codecs, remotes, HTTP | [Network](references/network.md) |
| What replicates between server and clients | [Replication](references/replication.md) |
| Module layout, startup, players, cleanup, replicated values | [Module patterns](references/runtime.md#module-patterns) |
| Lifecycle, tasks, Signals, PlayerData, Actors, profiling, assets | [Runtime](references/runtime.md) |
| Logs and diagnostics | [Logging](references/logging.md) |
| GUI behavior | [GUI](../rblx-gui/SKILL.md) |
| Test selection, specs or drivers; load before writing a driver | [Testing](../rblx-test/SKILL.md) |
| Subagent assignments | [Delegation](../rblx-plan/references/delegation.md) |
| Independent review | [Review](../rblx-review/SKILL.md) |

Before the first edit, take `lsp_diagnostics` on the target scripts and their direct callers. Check authority, lifecycle and affected performance before handing off. Use `lsp_diagnostics` on changed scripts and on callers that `lsp_navigate` references find for a signature change, and compare with the first reading. Run `harness check studio` ([checks](../../../TOOLS.md#checks)) on changed scripts. It prints one row per script and per new finding, counts old findings against the session baseline, blocks only on new errors and says on its last line whether types were checked. Report old findings as a count.
