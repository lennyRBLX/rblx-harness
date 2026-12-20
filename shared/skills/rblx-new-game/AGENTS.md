<!-- BEGIN rblx-harness project guidance -->
[TOOLS.md](TOOLS.md) indexes project and harness commands; read the entry a task needs.
Search shared modules and public types with `lsp_symbols` before writing a helper.

{{RULES}}

Do not edit `rblx-harness/` from this project. Propose all harness changes as prompts to run in the `rblx-harness/` project itself.

## Structure

| Region | Holds |
| --- | --- |
| `ServerScriptService.Services` | Server systems with `:Start()`. |
| `ServerScriptService.PlaceServices` | Services for one place. |
| `ServerScriptService.Modules` | Server-only helpers and vendored packages; no `:Start()`. |
| `StarterPlayerScripts.Controllers` / `PlaceControllers` | Client systems with `:Start()`. |
| `ReplicatedStorage.Packages` | Shared, game-agnostic helpers and vendored libraries. |
| `ReplicatedStorage.Modules` | Shared game data and pure logic. |
| `ReplicatedStorage.Types` | Public API types, one module per service or controller. |
| `ServerStorage.Plugins` | Studio plugin source. The developer saves each as a local plugin to install it. |

### Placement

1. If the client uses it, place it in `Packages` when it's game-agnostic, otherwise in `ReplicatedStorage.Modules`.
2. If it's server-only and owns gameplay state, remotes, lifecycle, or loops, make it a Service.
3. If it's a server-only helper used by several services, place it in `ServerScriptService.Modules`.
4. If one service uses it and no plugin requires it, make it a child of that service.

### Modules and Packages

- Wrap one API area or data job.
- Keep out `:Start()`, remotes, gameplay state, and lifecycle connections.
- Limit setup to reused Instances, caches, or registries.
- Never require a Service or Controller.
- Name after what it wraps, as a noun. No `Util`, `Helper`, or `Manager` suffixes.
- Give the server and client halves of a split helper the same name.

### Services

- Own one major domain: its state, remotes, and rules. Name the service after the domain.
- Expose public APIs; other systems use only those.
- Call the owning service instead of rebuilding its work.
- Feature services handle detection and their own feature's rules, then call core services.
- Dependencies point one way: feature → core → Modules and Packages.
- Add child services only for separate variants or subsystems.
- Shared services never require PlaceServices.

### Controllers

- Name a controller after its service. It owns input, prediction, and presentation; the server validates.
- Client-only domains can have a controller without a service.

## project

{{SUMMARY}}

## places

{{PLACES}}

## harness assets

{{ASSETS}}
<!-- END rblx-harness project guidance -->
