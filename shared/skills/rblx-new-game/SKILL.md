---
name: rblx-new-game
description: Inspect and scaffold multi-place Roblox projects with optional harness assets. Scripts live only in Studio. Use for setup, not features.
---

# Roblox project setup

Use the current directory as `ROOT`. Follow any existing project `AGENTS.md`.

1. Call `project_inspect` on the target project's `rblx_harness` MCP server to discover existing places, services and controllers. During first-time setup, list the folder if it has no server yet.
2. Resolve missing choices with [interview.md](references/interview.md). Record accepted fields: `harness scaffold project answer FIELD VALUE --root ROOT`.
3. For authorized harness setup, run `harness scaffold dependency setup --root ROOT --yes`. This adds and stages the fixed public submodule and `.gitmodules`. For an existing clone missing its checkout, use `harness scaffold dependency init --root ROOT`.
4. Emit: `harness scaffold project emit --root ROOT`. It writes only `manifest.json`, the AGENTS.md block, CLAUDE.md, README.md, TOOLS.md and `.gitignore`, and refuses a folder that holds script files. If integration fails, keep `manifest.json` and retry only `harness setup --project ROOT --from-state`.
5. Ask the developer to open each place, cloud-saved and never a local `.rbxl`. Confirm the place name, then run `harness --root ROOT studio map <Place> --studio-id <id>`. It records the open Studio's PlaceId in the AGENTS.md `## places` block.
6. Run `harness --root ROOT studio organize --place <Place> --studio-id <id>` for each place. It refuses a Studio whose PlaceId differs from the map. Reruns change nothing.
7. Share code across places with Roblox Packages; follow [layout.md](references/layout.md#roblox-packages).
8. Run `harness --root ROOT check project`.

Keep the multi-place layout, including one-place projects. Use [layout.md](references/layout.md) for module and asset choices. For test scaffolding, use [test procedure](../rblx-test/references/procedure.md).
