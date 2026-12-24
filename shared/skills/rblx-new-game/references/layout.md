# Setup choices

- Fields: `gameplay`, `places`, `services`, `controllers`, `assets`, `harness`.
- Services/Controllers: `shared: Name, Name; Place: Name` or `none`. New names are bare PascalCase nouns, letters/digits, starting with a letter; no Service/Controller suffix. Propose detected modules first; exclude harness assets.
- Assets: `packages`, `services`, `controllers`, or `all`. Root `manifest.json` stores choices and, later, the recorded Roblox Packages.
- Optional `manifest.json` field `out_of_scope`: an array of short strings naming systems the game lacks. Edit it in the manifest and run `harness setup --project ROOT --from-state`; setup lists it under `## project`.
- Optional `manifest.json` field `player_data`: the instance path of the PlayerData module, such as `ServerStorage/Game/PlayerData`, for a game that keeps it outside `ServerScriptService/Services/PlayerData`. `harness data-write` and `harness types write` read it.
- Install this skill nowhere inside a project. Ignore generated `.agents/`, `.codex/`, `.roblox` and Serena-owned `.serena/`. Preserve project docs and unrelated user configuration.

## Studio layout

`studio organize --place <Place>` builds one place in one commit and stamps `HarnessManaged=true`:

| Instance | Holds |
| --- | --- |
| `ReplicatedStorage.{Packages,Modules,Types}`, `ServerScriptService.{Services,Modules}`, `StarterPlayerScripts.Controllers` | Shared folders; later Roblox Packages |
| `ServerScriptService.Server`, `StarterPlayerScripts.Client` | Entry scripts from the harness templates |
| `ServerScriptService.{PlaceServices,Tests}`, `StarterPlayerScripts.{PlaceControllers,PlaceChildren,Tests}` | Place folders; also stamped `HarnessPlace=<Place>` |

- Confirmed `shared:` frames go in the shared folders, `<Place>:` frames in that place's folders. A selected harness asset with the same name replaces the frame.
- Selected harness assets arrive through `harness packages push` after the commit. Present instances are never replaced.
- `scaffold module --test <Mode>.<Name> --place <Place> --studio-id <id>` creates a spec under the side's `Tests` folder and pushes `TestSupport` beside it when absent.

## Roblox Packages

The eight shared roots are P1–P8: the six shared folders and both entry scripts. Only the developer can convert, insert and publish packages. The harness never publishes.

1. First place: the developer runs Convert to Package on P1–P8 with the universe's owner (it cannot change later) and enables AutoUpdate on each. Then run `harness packages record --place <Place> --studio-id <id>`.
2. Each later place: run `studio organize`, then the developer inserts P1–P8 from the Toolbox and enables AutoUpdate. Check with `harness packages status --place <Place>`.
3. Edits to a package copy mark it `changed`. When checks pass, the developer runs Publish to Package; run `packages record` again.
4. Release: the developer opens each other place (AutoUpdate) or runs Update All, then publishes each place. `packages status --all` lists any place still `behind`.

Keep place-specific code out of package roots; `check project` reports it as `place-code-in-package`.
