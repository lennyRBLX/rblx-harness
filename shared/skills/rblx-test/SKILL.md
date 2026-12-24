---
name: rblx-test
description: Select, write, or run Roblox tests. Use for Studio verification, test results, or profiler captures.
---

# Roblox tests

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

Test only the affected execution sides. Use shared `TestSupport` for lifecycle and output. Decode the full result before applying display limits or reporting a pass.

Use the project’s `rblx_harness` MCP tools for saved test results, logs and profiles. For a live Studio session, select its `studio_id` with Roblox Studio MCP `list_roblox_studios`. Start long or recording work through the connector as [connector calls](references/procedure.md#connector-calls) describes.

| Task | Load |
|---|---|
| Test selection, oracles, marks and spec writing | [Testing practice](references/practice.md) |
| Playtest sessions, driver readiness, metrics, live collection, cleanup or saved logs | [Execution](references/procedure.md) |
| Choose and compare CPU, frame or memory measurements | [Performance evidence](../rblx-optimize/references/measurement.md) |
| Fix and retry during Play | [Hot reload](references/hot-reload.md) |
| MicroProfiler capture or frame-time claim | [Captures](references/captures.md) |
| Output format or collectors | [Buffer protocol](references/buffer.md) |
