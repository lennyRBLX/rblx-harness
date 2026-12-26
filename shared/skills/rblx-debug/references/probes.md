# Engine probes

Use a probe after [engine evidence](../../rblx-writer/references/engine.md) leaves a fix-relevant engine question unresolved. Beside each question, write the lookup you ran and the part it left open, and probe only that part. A pass over the Creator Docs and API dump alone misses the house notes, records and references. Run and collect probes with the [test procedure](../../rblx-test/references/procedure.md). For gameplay reproductions, follow [testing practice](../../rblx-test/references/practice.md).

## Setup and observations

- Use a disposable place, or a playtest of the project place that leaves Edit unchanged. Name probe instances with a fixed prefix and scan for leftovers at the end.
- Before writing probes, survey the place once, read-only: colliding floor near spawn, scripts that set the camera type or bind render steps, streaming settings, avatar type and frame rate. Each probe builds the floor and stage it needs and checks the character's pose before measuring; a bad pose makes the probe unrun. When a place script blocks a probe, turn off only its running copy in the playtest.
- Before a probe that depends on rig or level geometry, read those numbers and check the design's figures against them. Measure limbs joint to joint and name the points used.
- When a build rests on a researched engine claim, probe the claim first and make each dependent step conditional on its result.
- Select the Studio instance with `list_roblox_studios`. For a custom probe, pass that `studio_id` and the target `datamodel_type` to the Studio connector's `execute_luau`. Serialize writes per datamodel.
- Record build, MCP version/executable, source revisions, settings, RunContext, location, caller and serial/parallel phase; mark unavailable values unknown.
- Record operation, before/requested/after values, exact error, effect, observer result, restart need, restoration and human report. Assignment, effect, persistence and replication are separate results.
- Validate service results: successful `pcall` may return nil; a later nil-index error does not prove access denial.

## Mutation protocol

Preflight before mutation. Track started owned changes; restore only those changes, including on errors. Failed preflight permits no restoration writes. Stop if restoration fails.

For paired writer/observer tests, acknowledge write before sampling and sampling completion before restoration. Bound deadlines and restore on errors. Separate writer readback from observer reads; ACK does not prove property arrival.

## Design rounds

- Run probes once every design question is answered and the user says to start. An order for one probe covers that probe.
- Before a probe round on a design, write each probe's edit plan against quoted design lines. After each apply, recheck the quotes still pending.
- Apply measured facts at once. Hold rule changes until follow-up probes settle them.
- Propose each probe-measured engine fact as a [house overlay entry](../../rblx-writer/references/engine.md#access-and-provenance).

## Conditional cases

Select only cases that can resolve the question; no full matrix or duplicate pass.

| Topic | Probe distinction |
|---|---|
| Signals | Record human editor setting separately from event timing; timing proves neither configured setting nor Default mapping. Calibration applies only to that event/run. Use `api_access` for an uncertain diagnostic member. |
| Workspace | Test documented Gravity writes with a falling part and separate-process observations. Configure streaming before fresh Play; keep read/write denials separate. Security metadata alone does not establish startup timing. |
| Modules | Query `harness api behavior modules` for existing runtime evidence. Compare require identity within one caller, then server/client/MCP separately. While stopped, compare source-edited and destroyed/recreated owned instances; retain old references. Fresh Play is a separate case. MCP cache lifetime needs caller-specific evidence. |

## Console transport limits

Studio 0.749.0.7491426, stopped Edit. Clear the disposable place's output before
printing each ASCII line with `TAB % TAB END SPACE` at the end. Read it with both
`harness studio output --contains <marker> --max-chars 100000` and Studio MCP
`get_console_output`. Length includes the marker and final space.

| Characters | Intact (CLI / MCP) | TAB kept | % kept | Trailing space kept |
| ---: | --- | --- | --- | --- |
| 1,024 | yes / yes | yes | yes | yes |
| 2,048 | yes / yes | yes | yes | yes |
| 4,096 | yes / yes | yes | yes | yes |
| 8,192 | yes / yes | yes | yes | yes |
| 16,384 | yes / yes | yes | yes | yes |
| 20,000 | yes / yes | yes | yes | yes |
| 20,001 | absent / truncated | — | — | — |
| 24,576 | absent / truncated | — | — | — |
| 32,768 | absent / truncated | — | — | — |
| 49,152 | absent / truncated | — | — | — |
| 65,536 | absent / truncated | — | — | — |

Studio MCP retained the 20,000-character line and replaced the 20,001-character line with a truncation marker. `execute_luau`
returned 100,000 ASCII characters intact and truncated 100,001 to 100,000 plus a marker. Use plain 8,192-byte buffer chunks and
read bulk data in 32,768-byte pages (65,536 hex characters). After a playtest (Studio 0.751, 2026-12), a saved test console kept
only its last 20,000 characters and cut long lines near 950. Studio's own log file still held the lost rows, so read long runs from there.
