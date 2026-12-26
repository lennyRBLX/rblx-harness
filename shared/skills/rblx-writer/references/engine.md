# Engine evidence

Load before relying on engine access, timing, replication, startup or cleanup.

1. Reuse scoped evidence for the caller, operation and environment. For what the engine does, run `harness api behavior NAME...` with members, classes, topics or plain words. It prints the matching house notes, behavior records and lines of these references. When member access is uncertain, call `api_access` on `rblx_harness` with the class and exact member names, for example `{"class_name":"BasePart","members":["CFrame","Anchored"]}`. Use `harness api inventory CLASS` for inherited properties, `harness api find WORD` when the name is unknown and `harness api doc Class.Member` for a member's docs text.
2. Read those rows before any docs text, and follow the lookups they name. A miss lists the topics, the closest harness entries and the closest docs passages; search further with `harness api docs TEXT`, then linked primary guides. State unknowns and the smallest next check.
3. Record caller, datamodel, operation, restrictions, exceptions, source revision and recheck conditions. Distinguish engine limits, tool limits and project rules.

## Access and provenance

- Check read/write/call security, capabilities, tags, inherited owner, class limits and serial/parallel phase separately. `Security=None` is insufficient; `ReadSafe` establishes only parallel reads.
- Record RunContext/location; ModuleScripts inherit caller privileges. Attributes use `GetAttribute`, not property access. MCP, Command Bar, plugins and game scripts are distinct callers; untested MCP access stays unknown.
- Read a property default in Studio before relying on the documented value.
- Assignment/readback proves neither effect, persistence nor replication. Decline known inaccessible operations; no retry loops or identity elevation.
- Resolve metadata/version conflicts at the decisive source, not by permissiveness. Researchers report stale caches to the primary, which runs `harness api --sync` and rechecks the affected facts, or labels them as from a stale dump.
- Before reusing rules for a package said to match another's API, read its public functions and types and list the differences.
- When a probe contradicts a requested rule, keep the behavior that meets the rule's purpose, test that purpose, and report the deviation with the measurement.
- A Studio connector action that needs a permission waits for the user to grant it on the experience's own permission set. List the Studios again before retrying.
- Keep human `house_overlay.txt` entries separate from sourced records; propose exact additions with evidence. With `--json`, batch `$ref` resolves through `shared`, then sibling fields; retain referenced evidence.

Author Script/LocalScript/ModuleScript source in stopped Edit. Distinguish authoring, cloning prepared code, object creation and activation. For unresolved behavior, use [probes.md](../../rblx-debug/references/probes.md).
