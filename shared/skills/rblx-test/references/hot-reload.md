# Hot reload

## Fit

- The bridge runs in Studio playtests and requires a renamed candidate clone beside the live module. It replaces the live export table's contents in place so callers holding that table see the new values.
- Patch singleton modules in singleton mode and pure modules in flat-export mode. Use a project adapter only for state the singleton table does not hold.
- Singleton mode takes find-and-replace pairs against the live source. Each pair must match exactly once; a pair that matches zero or several times refuses the whole patch. It rebinds changed functions onto the live singleton and keeps its state fields; undo restores the previous functions.
- Flat-export mode needs mutable flat tables with string keys and no metatable; [hot_reload](../../../../TOOLS.md#hot_reload) lists supported values. Use a project adapter for frozen, metatable or nested-table exports, when callers cache functions or copy exports, loops or threads retain old closures, or state lives in module locals or old Instances. The candidate starts with fresh locals.
- Read live state from Instances or the bridge, never from a connector `require`.
- Audit both versions, cloned children and callers. The candidate runs top-level code again, including connections, Instance creation, registrations and name or tag lookups. The target must be Archivable and the clone must contain no `BaseScript` descendants. Check for omitted non-Archivable descendants. When required, cloned child modules load fresh and unchanged sibling modules keep their cached state. Patch changed dependencies before their owners.
- The 8-second watchdog covers the whole patch or undo request, including any target and candidate requires. If the watchdog fires while the request is pending, it faults the bridge for the rest of the playtest. A non-yielding module can block the watchdog.
- `harness studio reload invoke` calls a function on a live module through the bridge and returns its values. `reload result` collects a call that is still running.

## Loop

Print Luau with `harness studio source snapshot` and `harness studio reload <action> --side <Server|Client> --session <id>`. Pass `--path`, `--source` and `--pairs` inline or as `-` on stdin, never as files. Run the printed Luau through Roblox Studio MCP `execute_luau` on the selected `studio_id` and matching `datamodel_type`.

1. Snapshot the target's digests. When `DraftMatches` is false, reconcile the draft and snapshot again. Pass `StoredDigest` as `--expected-digest`, and pass `--audited` after auditing the module and its callers.
2. Bootstrap a bridge in each affected datamodel once per playtest and poll until `Ready`. Use a new session ID per playtest with 1–48 ASCII letters, digits, underscores or hyphens. The folder is `__HarnessHotReload_<id>` under `ServerScriptService` on the server or the local player's `PlayerScripts` on the client. Bootstrap for a new player and recheck the bridge after reconnecting.
3. Read the target's `Revision` and `CanUndo` with `status`. Submit a patch at that revision. Run one mutation request at a time per bridge and poll its `RequestId` until `Applied`, `Failed` or `TimedOut`.
4. After `Applied`, exercise the failing behavior through its game caller on each affected side and client, then rerun the reproduction.
5. On a pass, keep the accepted source for stopped Edit. If behavior fails, undo at the current target revision and confirm the old behavior before revising and patching again. Undo restores one step of exports, advances the target revision and clears `CanUndo`. Module state and prior effects still need separate handling. After a `Failed` patch, the bridge leaves the exports and revision unchanged. Check for candidate side effects or external changes before retrying at the same revision.
6. End the reload loop at `TimedOut` or 24 retained candidates per bridge, including failed evaluations. Keep the bridge and candidates until Play ends because live closures can reference them. Continue any remaining work in stopped Edit and start fresh Play.

## Persist

- The runtime target's source stays unchanged. Keep the bridge and candidates out of persistent source.
- Let the playtest finish, then persist in stopped Edit. Snapshot the Edit target and pass its `StoredDigest` to `harness studio source persist --studio-id <id> --path <json> --expected-digest <digest>` with the accepted `--pairs` or `--source`. It writes through one batch-writer commit, which refuses when the digest or editor draft changed. Use `multi_edit` with the same pairs for edits outside one target. Copy accepted runtime property changes to their Edit templates.
- Close the fix with one fresh-Play run of the reproduction and affected specs to cover startup and fresh state.
