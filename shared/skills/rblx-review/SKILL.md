---
name: rblx-review
description: Review Roblox changes or implementation plans for Luau style, correctness, security, lifecycle, and performance risks.
---

# Roblox review

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance. Review changes, affected callers or plans. Keep source and Studio read-only. Use optimizer findings and their disposition when the user's request included an optimizer pass ([delegation](../rblx-plan/references/delegation.md)).

1. From the project root, run `harness check source --only style <path> [<path> ...]` with every changed Luau path that still exists. Report each checker error as a finding and give each advisory a verdict with its reason. Rely on the checker alone for its rules. If it is unavailable, report the check as unrun with the affected paths and reason, then continue with steps 2 and 3. Report any paths the checker excludes as skipped.
2. Apply the remaining [Luau style rules](../rblx-writer/references/style.md) to every changed Luau file and report each breach as a finding. Check parameter count, guard reachability, whether each function needs to exist, when owned tables are created, map types, comment intent, and name clarity. Check changed specs against the [testing practice](../rblx-test/references/practice.md) and verify that each changed action or remote has its test. Report a missing test as a finding. Check each new module or helper against the project's `PACKAGES.md` and a `find_function` search by its job; report a duplicate of an existing module as a finding that names the module to reuse.
3. Review correctness, security, lifecycle, and performance.
   - Trace authority, replication, data, types and lifecycle across owners and callers. Resolve disputed signatures with `find_function` and declared types with `find_type`. Use `type_check` when a changed contract needs static verification. For plans, check dependencies and acceptance criteria. Distinguish proposals from implemented behavior.
   - Use [engine evidence](../rblx-writer/references/engine.md) for API behavior.
   - For caching, coalescing or slower updates, verify lifetime, timing and ordering against the [runtime contracts](../rblx-writer/references/runtime.md). Check pooled resources against the [reuse rules](../rblx-writer/references/luau.md).
   - Check batching and deformation against the [movement rules](../rblx-optimize/references/mesh-deformation.md). Check supported readers and input validation against the [network contracts](../rblx-writer/references/network.md).
   - Check gain claims against the [measurement rules](../rblx-optimize/references/measurement.md). Reuse valid checks. Name the uncovered risk before requesting another.

Use `source_read` for exact source spans and `harness inspect --no-cache diff` for bounded [diff evidence](../../../TOOLS.md#evidence), including deletions.

Report each finding with path, line, rule ID, impact, evidence, and correction. Use the existing rule ID where available and a short, descriptive ID otherwise. If none remain, say so. Report material validation gaps.
