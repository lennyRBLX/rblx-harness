---
name: rblx-debug
description: Diagnose and fix Roblox failures and regressions from source, logs, or reproduction evidence.
---

# Roblox debugging

- Start from the reported failure and reuse evidence from its revision. Read live output with `get_console_output` and saved logs with `debug_console`, paging saved logs with `start_line=next_line`. Map stack frames to source with `find_function`. Decode a failed test with `test_decode`. Check type errors with `type_check` and `find_type`.
- When the cause stays open, reproduce the failure with the smallest check that shows it or run a probe that splits the likely causes. Get each result before dependent work.
- Before fixing a bug a player or caller can trigger, write a failing spec using [testing practice](../rblx-test/references/practice.md). Use [engine evidence](../rblx-writer/references/engine.md) and [probes](references/probes.md) for engine questions. Use temporary diagnostics for state only Play shows and remove them once the cause is known.
- In an authorized active playtest, use the [hot reload loop](../rblx-test/references/hot-reload.md) for a module that fits the bridge. Otherwise edit in stopped Edit and start a fresh Play.
- Close the fix by running the reproduction and affected specs once in fresh Play. Report the cause, change, checks and open limits.
- For task splits that benefit from subagents, use the [delegation rules](../rblx-plan/references/delegation.md).
