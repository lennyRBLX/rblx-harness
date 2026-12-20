---
name: rblx-gui
description: Build or connect native and React Luau GUI, including Studio plugin interfaces. Use rblx-writer for non-GUI code.
---

# Roblox GUI

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

Inspect GUI owners, stack, devices and behavior. Create a GUI module with `write_boilerplate` using `kind` `gui` and the `studio_id`. For Luau diagnostics in a component or its callers, use `lsp_diagnostics`. Give each layout or animated property one owner and release it at teardown. Use `rblx-writer` for non-GUI logic.

| Decision | Load/action |
|---|---|
| Engine contracts | [engine.md](../rblx-writer/references/engine.md) |
| Size, AutomaticSize, CanvasSize, AutomaticCanvasSize | `api behavior gui`; retain scale/offset, constraints and padding; separate minimum size, content, canvas and viewport |
| React/animation | [react.md](references/react.md) |
| Unicode slicing | [luau.md](../rblx-writer/references/luau.md) |
| Unresolved appearance/input | [visual-tests.md](references/visual-tests.md) |
| Prior research scope | [coverage.md](references/coverage.md) |
| Requested harness agents | [handoffs](../rblx-plan/references/delegation.md) |

For a new or reworked plugin UI, list each state and wireframe it at the default and minimum dock sizes, then build a clickable prototype on fake data. Write plugin Luau only after the user accepts the prototype.

Inspect simple text/spacing edits directly. Logs cannot prove visual acceptance.
