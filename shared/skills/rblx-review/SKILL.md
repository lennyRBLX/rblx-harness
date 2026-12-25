---
name: rblx-review
description: Review Roblox changes or implementation plans for Luau style, correctness, security, lifecycle, and performance risks.
---

# Roblox review

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance. Review changes, affected callers or plans. Keep source and Studio read-only unless the user also asks for a rewrite. Use optimizer findings and their disposition when the user's request included an optimizer pass ([delegation](../rblx-plan/references/delegation.md)).

1. From the project root, run `harness check studio --studio-id <id> --only style --path <instance path> [--path …]` with every changed script that still exists. Report each checker error as a finding and give each advisory a verdict with its reason. Rely on the checker alone for its rules. If it is unavailable, report the check as unrun with the affected scripts and reason, then continue with steps 2 and 3. Report any scripts the checker excludes as skipped.
2. Apply the remaining [Luau style rules](../rblx-writer/references/style.md) to every changed script and report each breach as a finding. Check parameter count, guard reachability, whether each function needs to exist, when owned tables are created, map types, comment intent, and name clarity. Check changed specs against the [testing practice](../rblx-test/references/practice.md) and verify that each changed action or remote has its test. Report a missing test as a finding. Check each new module or helper against an `lsp_symbols` search by its name and job; report a duplicate of an existing module as a finding that names the module to reuse.
3. Review correctness, security, lifecycle, and performance.
   - Report a hazard only with the caller and phase that reach it. Drop hazards with no reachable path.
   - Trace authority, replication, data, types and lifecycle across owners and callers. Resolve disputed signatures and declared types with `lsp_symbols`, `lsp_navigate` and `lsp_inspect` hover. Use `lsp_diagnostics` when a changed contract needs static verification. For plans, check dependencies and acceptance criteria. Distinguish proposals from implemented behavior.
   - Use [engine evidence](../rblx-writer/references/engine.md) for API behavior.
   - For caching, coalescing or slower updates, verify lifetime, timing and ordering against the [runtime contracts](../rblx-writer/references/runtime.md). Check pooled resources against the [reuse rules](../rblx-writer/references/luau.md).
   - Check batching and deformation against the [movement rules](../rblx-optimize/references/mesh-deformation.md), hot loops against the [Luau cost rules](../rblx-optimize/references/luau-costs.md) and packed layouts against the [buffer defaults](../rblx-optimize/references/formats.md#luau-buffer-defaults). Check supported readers and input validation against the [network contracts](../rblx-writer/references/network.md).
   - Check gain claims against the [measurement rules](../rblx-optimize/references/measurement.md). Reuse valid checks. Name the uncovered risk before requesting another.

When the user also asks for a rewrite, make it in stopped Edit under the [writer rules](../rblx-writer/SKILL.md), run `lsp_diagnostics` and `harness check studio` on the result, and report each check.

Use `read_script` for exact script lines, `search_scripts` for text across the place, `harness inspect diff --studio` for script changes since the session or lease began, and `harness inspect diff --studio --drafts` for editor drafts not yet committed. Use `harness inspect --no-cache diff` for other project files ([diff evidence](../../../TOOLS.md#inspect-and-coord)).

Report each finding with instance path, line, rule ID, impact, evidence, and correction. Use the existing rule ID where available and a short, descriptive ID otherwise. If none remain, say so. Report a tool finding you judge false with its rule ID and reason ([findings](../rblx-writer/references/style.md#findings)). Report material validation gaps.
