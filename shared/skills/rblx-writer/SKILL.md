---
name: rblx-writer
description: Write or change Roblox Luau gameplay, services, controllers, and plugin logic. Route GUI behavior to rblx-gui.
---

# Roblox implementation

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

Locate existing implementations with `find_function` and Luau declarations with `find_type`. Inspect owners and callers. Reuse same-side math, helpers, APIs and packages (WRIT20). Use `write_boilerplate` for a new script or module. Use `types write` for coordinated data and public type edits. Follow the [source style](references/style.md).

| Change | Guidance |
|---|---|
| Engine access and behavior | [Engine evidence](references/engine.md) |
| Rig pose, scale or hierarchy, clothing, materials, highlights, editable visuals | [FastCluster authoring](../rblx-optimize/references/fast-clusters.md#author-rendered-rigs) |
| Hot paths, high-volume data, performance | [Optimization](../rblx-optimize/SKILL.md) |
| Luau lookup, templates and type diagnostics | [Project tools](references/luau.md#project-tools) |
| Types, collections, text | [Language behavior](references/luau.md#language-behavior) |
| Codecs, remotes, HTTP | [Network](references/network.md) |
| Lifecycle, tasks, Signals, PlayerData, Actors, profiling, assets | [Runtime](references/runtime.md) |
| GUI behavior | [GUI](../rblx-gui/SKILL.md) |
| Test selection or source | [Testing](../rblx-test/SKILL.md) |
| Subagent assignments | [Delegation](../rblx-plan/references/delegation.md) |
| Independent review | [Review](../rblx-review/SKILL.md) |

Check authority, lifecycle and affected performance before handing off. Use `type_check` on changed Luau and callers affected by a signature change. Run applicable [source rule checks](../../../TOOLS.md#checks) on changed paths.
