---
name: rblx-new-game
description: Inspect and scaffold multi-place Roblox projects with optional harness assets and plugin support. Use for setup, not features.
---

# Roblox project setup

Use the current directory as `ROOT`. Follow any existing project `AGENTS.md`.

1. Call `project_inspect` on the target project's `rblx_harness` MCP server to discover existing places, services and controllers. During first-time setup, inspect the target's `*.project.json` files and mapped source directories if it has no server yet.
2. Resolve missing choices with [interview.md](references/interview.md). Record accepted fields: `harness scaffold project answer FIELD VALUE --root ROOT`.
3. For authorized harness setup, run `harness scaffold dependency setup --root ROOT --yes`. This adds/stages the fixed public submodule and `.gitmodules`. For an existing clone missing its checkout, use `harness scaffold dependency init --root ROOT`.
4. Emit: `harness scaffold project emit --root ROOT`. If integration fails, retain state and retry only `harness setup --project ROOT --from-state`.

Keep multi-place layout, including one-place projects. Use [layout.md](references/layout.md) for module/asset choices or setup integration. For test scaffolding, use [test procedure](../rblx-test/references/procedure.md).
