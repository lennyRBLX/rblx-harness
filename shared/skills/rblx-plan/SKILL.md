---
name: rblx-plan
description: Create or update Roblox implementation plans with owners, contracts, dependencies, and acceptance evidence. Use for Plan Mode or requested plans.
---

# Roblox plans

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

Keep the user's format and required Plan Mode wrapper. Use [PLAN.md](../../PLAN.md) as a template, not state. Write a plan file only when requested or needed for coordination; use native planning/progress tools when available.

State the outcome. Give each dependency-ordered step a stable ID, owner, instance paths, change, status and acceptance evidence. Include signatures, data flow, authority, lifecycle and Luau types where needed. Read the owning services' public APIs and remotes before drafting the steps that use them; when Studio is unavailable, mark those steps pending. Cite existing functions and type declarations found with `lsp_symbols`. Mark proposed contracts and use [engine evidence](../rblx-writer/references/engine.md) for engine decisions. Choose how things move, how data is stored and how often it is sent from the [performance guidance](../rblx-optimize/SKILL.md) before writing the steps that depend on the choice. When a system replaces part of the default character or camera, list the engine defaults it leaves on, each with an owner and a check.

For a reorganize-only change, write what stays unchanged as pass/fail checks. Each proposal names its change, lines saved, the checks that prove it changes nothing, and its risk. Ask before any module merge or split.

State plans as current fact, with no dates, approval history, round results or acceptance notes. Round results go to the round's report file. When work is approved, remove it and the prompts waiting on it. Merge settled Decisions, Unresolved and Pre-implementation tests into steps; remove resolved rows and empty tables.

Write pre-implementation tests as runnable specs: context, inputs, numeric pass mark and the step branch each result selects, written before the run. Each acceptance line names the unit counted, the comparison and the tolerance, and defines each counted term once. Split a line that mixes causes into stages in causal order; each stage holds from source in repeat trials before the next starts, and every stage is re-scored after each change. State their status in one place, and leave building and running them to a later session.

Mark open design holes and readings of the user's words *(open)* in place. Ask about them in chat and replace each mark with the answer. Use `rblx-test` for test decisions and its [procedure](../rblx-test/references/procedure.md) when planning execution. When the user asks for harness agents, use [handoffs](references/delegation.md).

| Work | Load |
|---|---|
| Port a reference game's design | [Porting](references/porting.md) |
| Write an engine-agnostic design doc | [Design docs](references/design-docs.md) |
