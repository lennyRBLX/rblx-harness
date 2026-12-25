# Hot reload

## Fit

- The bridge runs in Studio playtests and requires a renamed candidate clone beside the live module. It replaces the live export table's contents in place so callers holding that table see the new values.
- Patch singleton modules in singleton mode and pure modules in flat-export mode. Use a project adapter only for state the singleton table does not hold.
- Singleton mode takes find-and-replace pairs against the live source. Each pair must match exactly once; a pair that matches zero or several times refuses the whole patch. It rebinds changed functions onto the live singleton and keeps its state fields; undo restores the previous functions.
- Flat-export mode needs mutable flat tables with string keys and no metatable. Supported values are functions, strings, booleans, numbers excluding NaN, Vector2, Vector3, CFrame, Color3, EnumItem, UDim, UDim2 and NumberRange. Use a project adapter for frozen, metatable or nested-table exports, when callers cache functions or copy exports, loops or threads retain old closures, or state lives in module locals or old Instances. The candidate starts with fresh locals.
- A module required in stopped Edit keeps its first copy, so later edits don't show there. Call draft code in stopped Edit with `harness studio source run`, and test edits in Play with hot reload. Read live state from Instances or the bridge, never from a connector `require`.
- Audit both versions, cloned children and callers. The candidate runs top-level code again, including connections, Instance creation, registrations and name or tag lookups. The target must be Archivable and the clone must contain no `BaseScript` descendants. Check for omitted non-Archivable descendants. When required, cloned child modules load fresh and unchanged sibling modules keep their cached state. Patch changed dependencies before their owners.
- The 8-second watchdog covers the whole patch or undo request, including any target and candidate requires. If the watchdog fires while the request is pending, it faults the bridge for the rest of the playtest. A non-yielding module can block the watchdog.
- `harness studio reload invoke` calls a function on a live module through the bridge and returns its values; `invoke --request <id>` collects a call that is still running. `reload run` runs Luau files from a dot folder of the project in the bridge's VM, `reload gui` lists a client's clickable GUI objects with their click points, and `reload watch` records an instance's signals and changes.

## Loop

Run `harness studio source snapshot` and `harness studio reload <action> --side <Server|Client> --session <id>` with `--studio-id <id>` or `--place <Name>`. Each runs in that window and prints the decoded reply; repeat `--studio-id` to run several windows at once. Pass `--path`, `--source` and `--pairs` inline or as `-` on stdin, never as files. Only `reload run --file` takes files, and those are the agent's own Luau.

1. Snapshot the target's digests; repeat `--path` for several scripts. Each `Scripts` entry carries one script's digests. When `DraftMatches` is false, reconcile the draft and snapshot again. Pass `StoredDigest` as `--expected-digest`, and pass `--audited` after auditing the module and its callers.
2. Bootstrap a bridge in each affected datamodel once per playtest; it returns once the bridge is `Ready`. Use a new session ID per playtest with 1–48 ASCII letters, digits, underscores or hyphens. The folder is `__HarnessHotReload_<id>` under `ServerScriptService` on the server or the local player's `PlayerScripts` on the client. Bootstrap for a new player and recheck the bridge after reconnecting.
3. Read the target's `Revision` and `CanUndo` with `status`. Submit a patch at that revision. Run one mutation request at a time per bridge. Patch and undo return `Applied`, `Failed` or `TimedOut`; read a `Pending` one with `status`.
4. After `Applied`, exercise the failing behavior through its game caller on each affected side and client, then rerun the reproduction.
5. On a pass, keep the accepted source for stopped Edit. If behavior fails, undo at the current target revision and confirm the old behavior before revising and patching again. Undo restores one step of exports, advances the target revision and clears `CanUndo`. Module state and prior effects still need separate handling. After a `Failed` patch, the bridge leaves the exports and revision unchanged. Check for candidate side effects or external changes before retrying at the same revision.
6. End the reload loop at `TimedOut` or 24 retained candidates per bridge, including failed evaluations. Keep the bridge and candidates until Play ends because live closures can reference them. Continue any remaining work in stopped Edit and start fresh Play.

## Persist

- The runtime target's source stays unchanged. Keep the bridge and candidates out of persistent source.
- Let the playtest finish, then persist in stopped Edit. Snapshot the Edit target and pass its `StoredDigest` to `harness studio source persist --studio-id <id> --path <json> --expected-digest <digest>` with the accepted `--pairs` or `--source`. It writes through one batch-writer commit, which refuses when the digest or editor draft changed. Use `edit_script` with the same pairs for edits outside one target. Copy accepted runtime property changes to their Edit templates.
- Close the fix with one fresh-Play run of the reproduction and affected specs to cover startup and fresh state.
