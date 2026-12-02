---
name: rblx-debug
description: Diagnose and fix Roblox failures and regressions from source, logs, or reproduction evidence.
---

# Roblox debugging

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

Start from the reported failure and reuse evidence from the affected revision. Choose the tool that matches the evidence.

- **Studio output.** Read live output with the Studio connector's `get_console_output` for the selected Studio ID. For a project-local saved log, call `debug_console` on the project’s `rblx_harness` MCP server. Continue with `start_line=next_line` when another page is needed. Map a frame's script through the place configuration and pass its project-relative path and source line to `find_function`.
- **Harness test failure.** Call `test_decode` on the saved test log with the side, script and run ID to recover the failed assertion and its evidence.
- **Luau type error.** Call `type_check` on the affected source. Use `find_type` to inspect the declaration named in a diagnostic.

If the cause remains open, reproduce the failure or choose a probe that distinguishes likely causes. Fix it through the applicable implementation skill, check the reported failure and report the cause, change and remaining limits.

Load [engine evidence](../rblx-writer/references/engine.md) for engine decisions, [probes](references/probes.md) for unresolved runtime questions and [testing](../rblx-test/SKILL.md) for diagnostics or acceptance tests. In an authorized active playtest, check [hot reload](../rblx-test/references/hot-reload.md) before restarting. Obtain probe results before dependent work. For task splits that benefit from subagents, use [handoffs](../rblx-plan/references/delegation.md).
