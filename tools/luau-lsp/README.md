# luau-lsp Studio build

Luau LSP 1.70.1 with a per-place Studio plugin listener, and its companion plugin `LuauLSPCompanion.rbxmx`. Both are tracked here with `SHA256SUMS`; nothing downloads them. Only macOS arm64 is supplied.

| Cmd | Effect |
|---|---|
| `luau-lsp lsp --studio-place-id <PlaceId>` | Serve LSP on stdio and accept the plugin on port `20000 + PlaceId % 12768` |
| `luau-lsp lsp --studio-port <port>` | Accept the plugin on an explicit port |
| `LUAU_LSP_STUDIO_PLACE_ID=<PlaceId>` | Set the PlaceId for editors that cannot pass arguments |

## Install

- `harness hook session-start` installs both files. It blocks when a copy here differs from `SHA256SUMS`.
- Otherwise it hash-compares and atomically replaces `~/.local/bin/luau-lsp` (mode 755; a differing old file stays as `luau-lsp.replaced-<sha8>`) and the plugin in `~/Documents/Roblox/Plugins` or `%LOCALAPPDATA%\Roblox\Plugins`.
- It warns when `luau-lsp` on `PATH` resolves elsewhere, and asks for a Studio restart after a plugin install while Studio runs. Harness commands always run `~/.local/bin/luau-lsp`.
- Blockers are recorded under `~/.cache/harness/lsp/`. `install.lock` there serializes sessions.
- After changing either file, regenerate the sums from this folder: `shasum -a 256 luau-lsp LuauLSPCompanion.rbxmx > SHA256SUMS`.

## Plugin and server

- After a Studio restart the plugin starts automatically and derives the port from `game.PlaceId`. Unpublished places use PlaceId 0.
- It retries every 2 seconds until a server with the same PlaceId answers, resends the DataModel after a server restart and follows PlaceId changes.
- The server serves one Studio session at a time. Other sessions get 409 until the owner clears, unloads or misses heartbeats for 10 seconds.
- Endpoints: `GET /info`, `GET /get-file-paths`, `POST /full`, `POST /clear`, on `127.0.0.1` and `[::1]`. The server refuses a port another process already answers on.
