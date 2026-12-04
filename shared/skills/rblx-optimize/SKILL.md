---
name: rblx-optimize
description: Assess Roblox performance in source, plans, or profiler captures. Use for hot paths, frame cost, memory, storage, or transport.
---

# Roblox performance

Follow project `AGENTS.md` and use the [shared rules](../../CORE.md) when it lacks Roblox guidance.

Assess source, plans and runtime evidence. You may capture profiling evidence in the selected Studio datamodel. Keep source and place read-only.

For a source review, run `harness check studio --studio-id <id> --only performance --path <instance path>` on the affected scripts. Report each relevant finding's rule, location and how to measure its cost.

| Work | Guidance |
|---|---|
| Per-frame work, engine calls, physics, rendering, replication, parallel work | [Engine and platform costs](references/engine-costs.md) |
| FastCluster spikes, avatar rebuilds, skinned mesh edits, delayed work after streaming | [FastCluster updates](references/fast-clusters.md) |
| Independent parts, articulated assemblies, bones, runtime meshes | [Mesh deformation and rigid movement](references/mesh-deformation.md) |
| Hot Luau loops, allocation, strings, native code generation | [Luau hot paths](references/luau-costs.md) |
| Packed fields, numeric arrays, remote and storage formats | [Compact formats](references/formats.md) |
| Lookup keys, scans, indexes, sorting, spatial hashes | [Keys and access patterns](references/keys.md) |
| Frame intervals, spikes and scope time | Capture with `microprofiler_snapshot`. Reuse viewer-data with `profile_frames` and `profile_flamegraph`. [Performance evidence](references/measurement.md) |
| Memory by category, retention and long trends | Read capture counters or saved Stats with `profile_memory`. Use `studio_stats` for long trends. [Performance evidence](references/measurement.md) |
| Paired timings and gain claims | [Performance evidence](references/measurement.md) |
| Engine access and behavior | [Engine evidence](../rblx-writer/references/engine.md) |
| Subagent assignments | [Delegation](../rblx-plan/references/delegation.md) |

Route edits through [implementation](../rblx-writer/SKILL.md) and independent review through [review](../rblx-review/SKILL.md).
