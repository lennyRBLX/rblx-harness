---
name: rblx-plan
description: Create or update Roblox implementation plans with owners, contracts, dependencies, and acceptance evidence. Use for Plan Mode or requested plans.
---

# Roblox plans

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

Keep the user's format and required Plan Mode wrapper. Use [PLAN.md](../../PLAN.md) as a template, not state. Write a plan file only when requested or needed for coordination; use native planning/progress tools when available.

State the outcome. Give each dependency-ordered step a stable ID, owner, paths, change, status and acceptance evidence. Include signatures, data flow, authority, lifecycle and Luau types where needed. Cite existing functions and type declarations using `find_function` and `find_type`. Mark proposed contracts and use [engine evidence](../rblx-writer/references/engine.md) for engine decisions.

Merge settled Decisions, Unresolved and Pre-implementation tests into steps; remove resolved rows and empty tables. Use `rblx-test` for test decisions and its [procedure](../rblx-test/references/procedure.md) when planning execution. For task splits that benefit from subagents, use [handoffs](references/delegation.md).
