---
name: rblx-debug
description: Diagnose and fix Roblox failures and regressions from source, logs, or reproduction evidence.
---

# Roblox debugging

- Start from the reported failure and reuse evidence from its revision. Read live output with `get_console_output` and saved logs with `debug_console`, paging saved logs with `start_line=next_line`. Pass `place` to `debug_console` to name each frame's function, and read the lines with `read_script`. Decode a failed test with `test_decode`. Check type errors with `lsp_diagnostics` and find declarations with `lsp_symbols`.
- When the reporter's session is live, read its datamodels and capture each client before building your own reproduction. Change nothing in it.
- When the cause stays open, reproduce the failure with the smallest check that shows it or run a probe that splits the likely causes. Reproduce with the reporter's saved attributes and client count before changing settings. Get each result before dependent work.
- Match a known symptom to its contract before probing. A mesh that stays still, shades flat or loses to an animation: the [pose contracts](../rblx-optimize/references/mesh-deformation.md#preserve-the-pose-and-geometry-contracts). A value that jumps, wraps or loses its fraction after encoding: the [codec rules](../rblx-writer/references/network.md#codecs). Code that is fast in Studio and slow on a client: the [native code rules](../rblx-optimize/references/luau-costs.md).
- When two drivers or runs disagree, diff the code first, then every global and engine value each one writes. Prove the cause with a control run that changes only that value.
- Before fixing a bug a player or caller can trigger, write a failing spec using [testing practice](../rblx-test/references/practice.md). Use [engine evidence](../rblx-writer/references/engine.md) and [probes](references/probes.md) for engine questions. Use temporary diagnostics for state only Play shows.
- In an authorized active playtest, use the [hot reload loop](../rblx-test/references/hot-reload.md) for a module that fits the bridge. Otherwise edit with `edit_script` in stopped Edit and start a fresh Play.
- Start long or recording work through the connector as [connector calls](../rblx-test/references/procedure.md#connector-calls) describes.
- Close the fix by running the reproduction and affected specs once in fresh Play. Report the cause, change, checks and open limits.
- When the user asks for harness agents, use the [delegation rules](../rblx-plan/references/delegation.md).
