---
name: rblx-optimize
description: Assess Roblox performance in source, plans, or profiler captures. Use for hot paths, frame cost, memory, storage, or transport.
---

# Roblox performance

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

For existing code, identify the workload and affected budget. Reduce work or frequency, then batch engine calls or use an equivalent cheaper API. Tune Luau last. Stop when the workload meets its budget.

For a source review, call the project's `rblx_harness` MCP tool `performance_audit` with the affected Luau paths. Report each relevant finding's rule, location and how to measure its cost.

| Work | Guidance |
|---|---|
| Per-frame work, engine calls, physics, rendering, replication, parallel work | [Engine and platform costs](references/engine-costs.md) |
| FastCluster spikes, avatar rebuilds, skinned mesh edits, delayed work after streaming | [FastCluster updates](references/fast-clusters.md) |
| Independent parts, articulated assemblies, bones, runtime meshes | [Mesh deformation and rigid movement](references/mesh-deformation.md) |
| Hot Luau loops, allocation, strings, native code generation | [Luau hot paths](references/luau-costs.md) |
| Packed fields, numeric arrays, remote and storage formats | [Compact formats](references/formats.md) |
| Lookup keys, scans, indexes, sorting, spatial hashes | [Keys and access patterns](references/keys.md) |
| Live Studio measurements, saved profiler dumps, paired timings and gain claims | [Performance evidence](references/measurement.md) |
| Engine access and behavior | [Engine evidence](../rblx-writer/references/engine.md) |
| Subagent assignments | [Delegation](../rblx-plan/references/delegation.md) |

Route edits through [implementation](../rblx-writer/SKILL.md) and independent review through [review](../rblx-review/SKILL.md).
