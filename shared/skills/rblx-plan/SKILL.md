---
name: rblx-plan
description: Create or update Roblox implementation plans with owners, contracts, dependencies, and acceptance evidence. Use for Plan Mode or requested plans.
---

# Roblox plans

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

Keep the user's format and required Plan Mode wrapper. Use [PLAN.md](../../PLAN.md) as a template, not state. Write a plan file only when requested or needed for coordination; use native planning/progress tools when available.

State the outcome. Give each dependency-ordered step a stable ID, owner, paths, change, status and acceptance evidence. Include signatures, data flow, authority, lifecycle and Luau types where needed. Cite existing functions and type declarations using `find_function` and `find_type`. Mark proposed contracts and use [engine evidence](../rblx-writer/references/engine.md) for engine decisions.

State plans as current fact, with no dates, approval history or acceptance notes. When work is approved, remove it and the prompts waiting on it. Merge settled Decisions, Unresolved and Pre-implementation tests into steps; remove resolved rows and empty tables.

Write pre-implementation tests as runnable specs: context, inputs, numeric pass mark and the step branch each result selects. State their status in one place, and leave building and running them to a later session.

Mark open design holes and readings of the user's words *(open)* in place. Ask about them in chat and replace each mark with the answer. Use `rblx-test` for test decisions and its [procedure](../rblx-test/references/procedure.md) when planning execution. When the user asks for harness agents, use [handoffs](references/delegation.md).
