# Runtime contracts

## Module patterns

Follow the [module architecture](../../../CORE.md#modules) first.

- Name public APIs in PascalCase and internal colon methods in lowerCamelCase. Keep data helpers, cleanup callbacks and callback adapters local. Name Troves `_t`, or the first letter of the clearest name when `_t` is taken.
- Start children with `task.spawn(Child.Start, Child)`.
- `:Start()` takes only `self`, wires startup and enumerates existing state. It returns nothing unless a caller needs it. Declare cyclic dependencies as `nil` locals with a written type beside the other dependencies, and assign them in `:Start()` (WRIT35). Without the type, type error 1024 stays. Loop with `while shared.Running do`.
- Use internal `playerAdded` and `characterAdded` methods and local `cleanupPlayer` and `cleanupCharacter` helpers. Enumerate existing players with `task.spawn(self.playerAdded, self, player)` before connecting `Players.PlayerAdded`. Keep `playerAdded` independent of profile readiness; use `PlayerData.Ready` only for work that needs a loaded profile.
- Use `DEFAULT_STATE` for player and NPC state and `DEFAULT_CHARACTER_STATE` for state reset on respawn. Use `m.State` for one player and `m.__players` with `GetState` for several.
- Gate data access with `PlayerData:Valid(player)`. Check PlayerData and getter results by truthiness.
- Release owned connections, tasks and instances when their gameplay lifetime ends. Skip module teardown, shutdown cleanup, `BindToClose` and cleanup of permanent `Start()` connections. Create collections and subscriptions when first needed. Pass context as the third argument of `EntityCleanup:Add`.
- Call connection handlers directly unless order, batching or concurrency needs scheduling. Yielding alone does not justify `task.defer`.
- Use `Event` for remotes, `Global` for shared ValueObjects and `Exclusive` for player-private ValueObjects, kept out of `PlayerGui`. Name the method behind `Exclusive:Set()` `updatePlayerReplicatedInfo` and call it through `self`. Leave Player-owned replicated Instances to the Player lifecycle; skip departure-removal flags.
- Before mutating on a remote, validate its types, sizes, finite ranges and ownership. Keep sends and receives free of varargs and new rate limits.

## Contracts

Use [engine evidence](engine.md) for streaming, signals, replication, persistence, module caches and API thread safety.

- Follow the [module patterns](#module-patterns) for players. Connect other lifecycle and tag signals before enumeration. Handle removal during setup and subscribe readiness waiters without missing prior completion or immediate delivery.
- Make repeatable attachment setup idempotent. For services and controllers started once by their startup owner, rely on that lifecycle contract. Add startup guards only when repeated startup is supported or can occur.
- Register with a dependent subsystem before parenting. Release in reverse order before destroying, on success, retirement and every failure.
- A system tuned at a reference physical value owns that value as a constant and offsets each assembly it owns, not the global setting.
- Register owned cleanup helpers with `EntityCleanup:Add`. Leave automatic lifecycle dispatch to the `Server` and `Client` entry scripts; do not call `EntityCleanup:Remove` or duplicate dispatch in services, controllers, or their children. Never wrap an `EntityCleanup` API call in `pcall` or `xpcall`, including through closures or method references.
- Define owner operations at module scope, including operations called only during startup. Keep short signal adapters inline in `Start()` and call owner methods through the captured `self`.
- Call `task.spawn` directly when no task handle is needed. When passing a colon method, pass its receiver explicitly.
- Use Signals for notifications. Use explicit `Add`/`Remove` APIs for registered work.
- Separate require from Start/init. Keep paths static and acyclic; check prefixes, replication readiness and engine/project resolver support. `.luaurc` aliases alone do not prove engine support.
- Use a change signal when timing and order allow. Property signals supply no value, so read it. Distinguish ValueBase.Changed, Instance.Changed, exact class lookup and inheritance.
- Choose frame callbacks by phase and unbind your render callbacks. Key per-frame caches on `DistributedGameTime`, which advances only between `PreSimulation` and `PostSimulation`, by the step's own length: 1 to 16 substeps of 1/240 s, most often four. A client slowed by its own work fires `PreSimulation` once per drawn frame with a larger `dt`. An idle test client can draw about 15 fps while its physics stays near 60 Hz. Order systems explicitly. Client `PostSimulation` handlers run newest first, so `:Wait()` resumes before earlier `Connect` handlers. (Studio 0.751, 2026-12)
- Resolve repeatedly used Instances once per valid lifetime. Refresh references at respawn, replacement, or stream-in and release them on removal. Coalesce writes only when consumers tolerate the resulting notifications, order and freshness. Run cosmetic motion on clients when they can reconstruct it from shared inputs. Keep gameplay outcomes with their authoritative owner.
- When setup can run off-tree, finish the properties and descendants required by observers before parenting the root into the live tree.
- Pair explicit `task.desynchronize()` with `task.synchronize()` before every exit. Parallel callbacks need no opener; synchronize before unsafe APIs, including reads. Require dependencies in serial. Phase changes are not a nested stack.
- Use Actor messages for discrete work items and results. Treat ordinary table payloads as copies. Use `SharedTable` when Actors need shared mutable state and have explicit write ownership or synchronization.
- Pair `debug.profilebegin/end` within one function across branches/loops. Close profiles after protected calls before handling/propagating errors. Review cancellation and indirect effects separately.
- Access owned PlayerData through `getPlayerData`. Keep session profiles and persistence operations inside PlayerData. Do not repeat validity checks without an intervening yield or state change.
- Keep persistence transforms repeatable; coordinate leave/shutdown saves. Bound retries with backoff/jitter, cancellation and deadlines; resolve ambiguous success before retrying non-idempotent work. MemoryStore is temporary; messaging is notification. Query current quotas.
- Check EditableImage/EditableMesh permissions and budgets; handle creation failure and release resources. Reuse buffers; batch drawing when measured useful. At startup, preload only assets needed for loading or spawn and check status. Use private seeded Random streams for determinism.

For a static audit of parallel calls or profile scopes, run `harness check studio --only performance` on the changed scripts. OPT15 and OPT20 check direct calls and structural flow. Review aliases, helper effects, throws, cancellation, Actor ancestry, thread safety and correlated branch conditions separately. Use the [measurement guide](../../rblx-optimize/references/measurement.md) to investigate runtime cost.

Sources: [parallel](https://create.roblox.com/docs/scripting/multithreading), [profiles](https://create.roblox.com/docs/studio/microprofiler/tag-code), [lifecycle](https://create.roblox.com/docs/players).
