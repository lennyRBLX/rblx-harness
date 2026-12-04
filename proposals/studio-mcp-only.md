# Studio MCP as the only home for scripts

Proposal, 2026-12-03. Scope: `rblx-harness` and every project it sets up.
Inventory of every affected site: [studio-mcp-only-inventory.md](studio-mcp-only-inventory.md)
(311 rows, A001–A311; IDs below refer to it).

## Outcome

Scripts exist only in Roblox: in Studio places and in Roblox Packages. Agents
read and edit them through the Roblox Studio MCP. Every harness tool that reads,
checks, writes, indexes or tests a script reaches it through the Studio MCP and
holds its text only in memory. Git repositories remain for project state that
is not script source.

## Rules

| ID | Rule | Enforced by |
|---|---|---|
| R1 | Zero Studio scripts → filesystem. No harness command, cache, log, artifact, temp file or generated doc holds script source read from Studio. | In-memory source type, sentinel test, project file guard (S2, S14) |
| R2 | The harness does not reference filesystem script syncing. | Banned-term case in `check harness` (S14) |
| R3 | Harness `packages/` stays as source files. No committed `.rbxm`. A transient in-memory `.rbxm` may carry a package into Roblox on demand. | Transfer tool built on rbx-dom (S9) |
| R4 | Git stays. Setup builds the Studio organization from the existing interview and `manifest.json`. | Trimmed setup (S10) |
| R5 | Roblox Packages share Services, Controllers, Packages and Modules across places. | Package workflow (S11) |

R1 boundary: it binds the harness, agents and the project repository. Studio's
own internals (place download cache, Auto-Recovery backups) and the agent host's
transcripts are outside harness control; see Decisions D6 and D7. The
companion plugin is a supplied tool asset that Studio loads from its Plugins
folder. It carries the instance tree, never script text, and R3 covers
`packages/` only.

## Verified facts

| Fact | Evidence |
|---|---|
| Studio MCP exposes 41 tools. Script tools: `script_read`, `script_grep` (50-match cap), `script_search` (10 results), `multi_edit` (Edit only, creates scripts given `className`). | Tool schemas, this session |
| `execute_luau` can serialize and deserialize `.rbxm` buffers with `SerializationService` (round trip of a ModuleScript kept `Source`). | Probe on `HarnessMicroProfilerVerification.rbxl` |
| The `shared` table persists across `execute_luau` calls, so chunked transfers need no instances. | Probe |
| Each `execute_luau` call already runs inside a ChangeHistory recording; `TryBeginRecording` returns nil. Multi-script atomicity must happen inside one call. | Probe |
| `execute_luau` accepts code strings of at least 8 MiB (10 of 10 runs, 0.07–0.16 s each). Its return is capped at 100,000 characters: longer output is cut without an error and ends in `... (truncated)`. | Spike T1 |
| `PackageUIService` is nil from `execute_luau`, and `PackageLink` cannot be created. `AutoUpdate`, `Status` and `ModifiedState` are RobloxScriptSecurity. `PackageId` and `VersionNumber` are readable. | Probe, API dump |
| `AssetService:CreateAssetVersionAsync` (`IsPackage` defaults to true) runs only in locally loaded plugins, so package publishing stays human (D10). | Creator docs |
| AutoUpdate applies when a place opens in Studio. Update All saves but does not publish. Live servers change only on republish. | Creator docs, Packages page |
| Studio's type checker is not readable. `ScriptEditorService:RegisterScriptAnalysisCallback` only adds diagnostics; `Enable Script Analysis` is RobloxScriptSecurity; no MCP tool returns diagnostics. | API dump, Creator docs |
| Lute 1.0.0 has `@lute/net` (`client`, `server`) and `syntax.parse(string)`, so rules can parse source received over loopback. | Probe |
| A Lute rule host that fetched 3,000 scripts (8.3 MB) over loopback ran in about 1.03× the file-based time with identical findings. | Spike T3 |
| `luau-lsp 1.70.1 lsp` returns the same diagnostics as `analyze` when it reads a source-free instance map (its sourcemap format with virtual `filePaths`) and receives every script through `textDocument/didOpen`. `$/plugin/full` alone leaves cross-module `require` unresolved. | Spike T2 |
| The custom `tools/luau-lsp/luau-lsp` (1.70.1, macOS arm64, SHA-256 `64d8073d…`) adds `lsp --studio-place-id <PlaceId>`, which listens for the companion plugin on 127.0.0.1 port 20000 + PlaceId % 12768, plus `--studio-port` and `--studio-max-body` (default 64 MiB). Each server serves one Studio session at a time. | `--help`, binary strings |
| The companion plugin `LuauLSPCompanion.rbxmx` (SHA-256 `80ba3179…`) derives the same port from `game.PlaceId`, refuses a server whose `/info` reports another PlaceId, retries every 2 s, and posts a gzip instance tree (`Name`, `ClassName`, `FilePaths`, `Children`) to `/full`. It sends no script text. `FilePaths` come from `InstanceFileSyncService` (Studio's file sync), so with no synced files the tree has no paths, and the server warns that require paths may be missing. | Plugin source, binary strings |
| On this machine, `~/.local/bin/luau-lsp` and `~/Documents/Roblox/Plugins/LuauLSPCompanion.rbxmx` match the harness copies. `tools/bin/luau-lsp`, the upstream 1.70.1 that setup downloads, differs (`b390bb61…`). | SHA-256, 2026-12-03 |
| The harness already runs its own Studio MCP client (spawns `StudioMCP`, calls `tools/call`). | `src/studio.rs:288-423` |
| `rbx_binary` 3.0.1 and `rbx_dom_weak` 4.2.0 (github.com/rojo-rbx/rbx-dom) are current; the harness already depends on `base64`. | crates.io |
| An `.rbxm` built with `rbx_binary` from Jest `_Index` (757 scripts, 119 Folders, 1.1 MB) and sent as base64 chunks through `execute_luau` deserializes in Studio with every script digest matching, without parenting anything or touching disk. | Spike T5 |
| No project Luau lives in the harness repo; project trees are generated. Rojo is never invoked, only its project format. | Inventory |

## Target architecture

```
Agent ──(script edits, reads, playtest, save)──▶ Roblox Studio MCP ──▶ Studio place
  │                                                  ▲                       │
  │                                                  │                       │ companion plugin: instance tree → POST /full
  │                                                  │                       ▼
  └──▶ rblx_harness MCP / CLI ──(execute_luau)───────┘     luau-lsp lsp --studio-place-id <PlaceId>
          │  in-memory SourceSet                           (one per place, 127.0.0.1:20000 + PlaceId % 12768)
          ├─▶ Lute rule host  ◀── loopback HTTP, per-run token               ▲
          └─▶ lsp broker ── stdio: documents and requests ───────────────────┘
Git: manifest.json, AGENTS.md, CLAUDE.md, README.md, TOOLS.md, rblx-harness submodule
Roblox: places (cloud-saved), shared Roblox Packages, place version history
```

### Studio MCP roles

| Group | Tools | Harness use |
|---|---|---|
| Scripts | `script_read`, `script_grep`, `script_search`, `multi_edit` | Agents' only edit path. Harness gates run after `multi_edit`. |
| DataModel | `search_game_tree`, `inspect_instance`, `execute_luau` | Harness reads `SourceSet`s, organizes places, transfers packages, runs batch writes. |
| Runtime | `get_studio_state`, `start_stop_play`, `get_console_output`, `character_navigation`, `user_keyboard_input`, `user_mouse_input`, `screen_capture`, `video_capture` | Tests, hot reload, playtest checks (unchanged). |
| Place and assets | `save_place`, `insert_asset`, `search_asset`, `upload_image`, `store_image` | Save checkpoints and package lookup. `insert_asset` is untested for package links (T7 skipped). |
| Environment | `list_roblox_studios`, `list_plugin_actions`, `open_plugin` | Place selection; refuse places with `file` set (local `.rbxl` writes scripts to disk). |
| Knowledge | `list_roblox_skills`, `get_roblox_skill`, `create_skill`, `edit_skill`, `http_get` | Engine evidence alongside `harness api`. |
| Jobs | `subagent`, `wait_job_finished`, `submit_feedback` | Optional. |
| Not used | `open_cloud_invoke` (D12), `generate_*`, `auto_setup_avatar`, `segment_mesh` | Out of scope. |

### In-memory source model (S1, S2)

`SourceSet { place_id, entries: [{ instance_path, class_name, run_context,
digest, text }] }` is read in pages through the harness's Studio MCP client,
because `execute_luau` returns at most 100,000 characters (T1):

1. One call walks the requested scope and keeps an index (instance path, class,
   run context, digest) and every text in `shared.__HarnessRead[<id>]`.
2. Page calls return the index, then each text the session cache lacks by
   digest, each page under 96 KiB after encoding. A return ending in
   `... (truncated)` is a hard error, never partial text.
3. A last call clears the slot.

A cold 10 MB place takes about 105 page calls at about 0.1 s each. The Rust
type has no path-writing API. The `rblx_harness` MCP server keeps a
session-lifetime cache keyed by digest. Disk caches hold no source, symbol text
or type declarations (the current type cache, A126/A154, keeps declarations and
must move to memory).

### Checks without files (S3, S4)

- **Rules (Lute).** A new `tools/rule_host.luau` replaces `lute lint <files>` and
  the file reads in `lint_pass.luau`, `fix_pass.luau` and `reuse.luau`
  (A076–A078, A092–A096). It fetches
  `http://127.0.0.1:<port>/<token>/sources` from the harness, parses with
  `syntax.parse`, runs the existing rule modules and posts findings back. T3
  ran 3,000 scripts (8.3 MB) this way in about 1.03× the file-based time with
  identical findings.
  Path-needle scoping (A093–A116) changes to instance paths, `ClassName` and
  `RunContext`. For example `/Services/Payments` becomes
  `ServerScriptService.Services.Payments`, and `.server.luau` becomes
  `ClassName == "Script"`.
- **Types (luau-lsp).** `lsp_diagnostics` on the per-place language server
  replaces `type_check` (A043–A058); see [Language server](#language-server-s4).
- **Lint overlap.** Rules that duplicate a Luau lint retire after a parity run
  on the rule fixtures. The first candidate is WRIT48's unused-binding half
  (`LocalUnused`, `FunctionUnused`, `ImportUnused`); its unused-store half
  stays. `check project`'s module header and typed-public-function checks read
  `luau_symbols` today. They become a Lute rule over the `SourceSet`, because
  they check written annotations, which the language server does not report.
- **Studio display.** After the harness checks, it can register a Script
  Analysis callback through `execute_luau` that shows WRIT, BC and OPT findings
  in Studio's Script Analysis window. This is optional and display-only.
- **Long term.** Two pure-Luau parsers could run the rules inside Studio and
  retire Lute:
  - LuauParser (github.com/vantoanvh/LuauParser) produces an AST and CST with
    0-indexed spans, tracks Luau 0.710 and was active through Oct 2026. It has
    no stated license.
  - luaup (github.com/jackhexed/luaup) is lossless and undocumented.

  Neither can be vendored until it has a license and passes a parity run
  against the rule fixtures. A Rust port on `full-moon` is the other way to
  retire Lute.

### Language server (S4)

The custom luau-lsp build and companion plugin in `tools/luau-lsp/` give agents
the full language server for every connected place.

- **Processes.** A per-project broker, `harness lsp serve`, runs one
  `luau-lsp lsp --stdio --studio-place-id <PlaceId>` per place in the AGENTS.md
  `## places` block. Each server listens for the plugin on 127.0.0.1, port
  20000 + PlaceId % 12768. The plugin in the Studio that has the place open
  derives the same port, checks the server's PlaceId through `/info`, and
  connects within 2 s. Every session in the project shares the broker through a
  Unix socket under `~/.cache/harness/lsp/` that carries no text. The broker
  exits 10 minutes after its last session ends.
- **Tree.** The plugin posts the instance tree to `/full` and resends it after
  renames, moves and server restarts. Each script carries the virtual path
  `studio/<escaped instance path>.luau`, resolved against the server's
  workspace root (D13). The escaping is `Codec.instancePath`, and the broker
  percent-encodes the path again when it forms a URI.
- **Documents.** The workspace root is an empty private temp directory. The
  broker opens every script at its virtual path with `didOpen`, using text from
  a `SourceSet`, so the server never reads a script file. A 10 MB place takes
  about 105 page calls (about 10 s) to open after the plugin connects.
- **Freshness.** Before each request, the broker sends one `execute_luau` call.
  It compares every script's `Source` with the copy kept in
  `shared.__HarnessLsp` in Studio memory, and returns the added, removed and
  changed paths. The broker fetches changed texts in pages and sends
  `didChange`, `didOpen` or `didClose`. Human edits in Studio and agent
  `multi_edit` calls both show up, and the `multi_edit` hook (guard 5) pushes
  touched scripts at once.
- **Edits.** Rename and code-action results are `WorkspaceEdit`s. The broker
  applies them through the batch writer (S5): digest check, one call, one undo
  step.
- **Settings.** The flags, definitions and `base.luaurc` are the ones
  `type_check` passes today: `--flag:LuauSolverV2=true` and
  `--definitions @roblox=H/tools/globalTypes.d.luau`. Crash reporting stays off,
  and logs never carry document text.
- **Failures.** A port held by another process, or two places that share a
  port, blocks that place with a named error. A crashed server restarts; the
  plugin sees a new session and resends the tree. A place whose Studio is
  closed answers `place-not-connected` with its port. Duplicate sibling script
  names share a path; the broker reports them as `ambiguous` and opens neither.

Agent tools in the `rblx_harness` MCP server take an instance path with 1-based
line and column:

| Tool | luau-lsp features | Replaces (D14) |
|---|---|---|
| `lsp_diagnostics` | Diagnostics, including type errors and Luau lints | `type_check` and the `luau-lsp analyze` runner |
| `lsp_symbols` | Workspace Symbols, Document Symbol, Folding Range | `find_function`, `find_type`, the `luau_symbols` index and the planned `module_index` |
| `lsp_navigate` | Go To Definition, Go To Type Definition, Find References, Call Hierarchy, Document Link | `types read --affected` |
| `lsp_inspect` | Hover with Moonwave doc comments (`---` and `--[=[ ]=]` next to the statement), Signature Help, Inlay Hints, Autocompletion, Color Provider, Semantic Tokens | None |
| `lsp_edit` | Rename, Code Actions | None |

`studio boot` and the `multi_edit` gate read `lsp_diagnostics` too. T2 showed
that cross-script `require` types need a path for each script, and D13 makes
the plugin supply it.

### Writes (S5)

Agents edit with `multi_edit`. Harness writers (`types write`, `data-write`,
`check style --fix`, `write_boilerplate`, scaffold frames, `lsp_edit`) build a
batch of
`{instance_path, expected_digest, new_text | create{class_name, parent}}` and
send it in **one** `execute_luau` call. T1 ran 8 MiB code strings; a larger
batch stages its text in `shared` over several calls, and the commit is still
one call. The commit checks every digest, writes
through `ScriptEditorService:UpdateSourceAsync` (respecting open editor
drafts), re-reads, and restores all originals from in-call memory on any
failure. One call is one Studio undo step. The disk journal and
`~/.cache/harness/type_cache` recovery (A126–A129) go away.

### Tests, freshness, hot reload (S6, S7)

- Specs live in Studio under `ServerScriptService.Tests` and
  `StarterPlayer.StarterPlayerScripts.Tests` (the same mount points the project
  files use today). `scaffold module --test` creates them with the batch writer.
- `TestSupport` and Jest (`_Index`) arrive through the transfer tool (S9) on
  demand.
- `test_decode` freshness (A140, A141) compares the recorded `S` digests against
  current Studio digests from one `execute_luau` call instead of against disk.
  `Codec` and `JestDriver` keep their digest rows.
- Hot reload keeps the bridge (A137, A138). `--source`, `--expected` and
  `--pairs` files become stdin or MCP arguments, and `--expected` becomes
  `--expected-digest`. Persisting after a playtest becomes `multi_edit` in Edit
  with the same pairs. `studio source snapshot` returns digests only, and
  `studio source persist` merges into the batch writer.

### Indexes, search and review (S8, S17)

- The language server replaces the harness symbol tools (D14). `lsp_symbols`
  replaces `find_function` and `find_type`, `lsp_navigate` replaces `types read
  --affected`, and Studio MCP `script_read` replaces `source_read`.
  `src/luau_symbols.rs` and `tools/luau_symbols/` go away.
- `project_inspect` keeps places, services and controllers from the manifest
  and the Studio tree, and takes symbols from `lsp_symbols`. WRIT20 reuse and
  `studio census` (A070–A080, A087, A090) read a `SourceSet`.
- `PACKAGES.md` (A169–A175) is retired with no replacement index. Workspace
  Symbols and hover over Moonwave header comments give the same names and
  summaries. `TOOLS.md` stays because it holds no scripts.
- `inspect diff` (A086) compares against the `rblx_harness` MCP server's
  in-memory snapshot taken at session start or at `coord begin`. Consumers of
  changed types come from Find References and Call Hierarchy on the symbols
  that differ from that snapshot. Place version history stays a human view in
  Studio (D5).
- `coord` leases key on `placeId` plus instance-path scopes. Worktree overlap
  no longer applies to scripts.
- `debug_console` (A045, A056, A057) returns the instance path and line.
  Document Symbol names the enclosing function, and the agent reads it with
  `script_read`.

## Session start (S16)

Every session in a project that `harness setup --project` set up (the
`.roblox` marker and `manifest.json` present) needs the custom luau-lsp
installed globally, the companion plugin installed, and a server running for
each place. `harness hook session-start` checks them from Claude Code's
`SessionStart` hook. The `rblx_harness` MCP server repeats the check when it
starts, which also covers hosts without that hook. `harness setup --project`
runs the same steps once and installs the hook next to the existing
`SubagentStop` and `SessionEnd` hooks.

| # | Requirement | Check | When it fails |
|---|---|---|---|
| 1 | The harness copies are intact | SHA-256 of `H/tools/luau-lsp/luau-lsp` and `H/tools/luau-lsp/LuauLSPCompanion.rbxmx` equals `H/tools/luau-lsp/SHA256SUMS` | Block. Nothing is installed from a damaged copy. |
| 2 | The global luau-lsp is the custom build | SHA-256 of `~/.local/bin/luau-lsp` equals the harness copy | Copy to a temp file in `~/.local/bin`, set mode 755, rename it over the old file and hash again. A different old file is kept as `luau-lsp.replaced-<sha8>`. |
| 3 | `luau-lsp` on `PATH` is that file | `command -v luau-lsp` resolves to `~/.local/bin/luau-lsp` | Warn with the shadowing path. The harness always runs the absolute path. |
| 4 | The companion plugin is installed | SHA-256 of `LuauLSPCompanion.rbxmx` in the Roblox Plugins folder (`~/Documents/Roblox/Plugins` on macOS, `%LOCALAPPDATA%\Roblox\Plugins` on Windows) equals the harness copy | Same atomic copy. If Studio is running, report that it must restart to load the plugin, unless T10 shows a live reload. |
| 5 | A server runs for each place | The broker answers, and each place's server listens on its port | Start the broker, which starts the servers |
| 6 | The plugin is connected | `/info` on each port reports a Studio session for that PlaceId | Report only: open the place in Studio, and the plugin connects within 2 s |

- Requirements 1, 2, 4 and 5 block. The hook prints the blocker into the
  session, and every Studio and language-server tool refuses with it until a
  later check passes. Requirements 3 and 6 only report.
- An install lock under `~/.cache/harness/lsp/` serializes sessions that start
  together. A broker whose running binary no longer matches the installed hash
  restarts its servers, and the plugin reconnects.
- The hook hashes four files (about 25 MB), starts the broker and returns. It
  does not wait for Studio.
- Only a macOS arm64 build is supplied today. Other platforms block on
  requirement 2 until a build and its hash are added.
- Report lines follow the setup format, for example
  `luau-lsp|OK|sha256:64d8073d`, `companion|INSTALLED|sha256:80ba3179` and
  `lsp:<Place>|LISTENING|127.0.0.1:<port>|plugin:connected`.

## Project setup without script files (S10)

The interview is unchanged: gameplay loop, places, services, controllers and
assets. `manifest.json` schema 1 is read as-is. Setup adds one optional field
and stops emitting trees.

| Step | Today | Proposed |
|---|---|---|
| Interview | `scaffold project answer` → `manifest.json` | Unchanged |
| Emit | Writes `shared/src`, `places/*/src`, `tests/*`, entry scripts, frames, `*.project.json` (A118–A125, A031) | Writes only `manifest.json`, the AGENTS.md block, CLAUDE.md, README.md, TOOLS.md and `.gitignore` |
| Integrate | Symlinks `packages/` into `shared/src` (A164–A166); `argon ensure` (A020) | `harness studio organize --place <Name>` per place, run in an open, cloud-saved Studio place whose PlaceId matches the AGENTS.md `## places` block |
| Validate | `project_gate` needs project files and folders (A027, A028, A198) | `check project` reads the manifest, the Studio tree, package links and the file guard |

`studio organize` is idempotent and makes one `execute_luau` call per place:

1. Create folders: `ReplicatedStorage.{Packages,Modules,Types}`,
   `ServerScriptService.{Services,Modules,PlaceServices,Tests}`,
   `StarterPlayer.StarterPlayerScripts.{Controllers,PlaceControllers,PlaceChildren,Tests}`.
2. Create the `Server` Script and `Client` LocalScript from the `SERVER_ENTRY`
   and `CLIENT_ENTRY` templates compiled into the binary (A120, A121).
3. Create the confirmed service and controller frames in the shared or
   place-specific folder that their `shared:` or `<Place>:` scope names.
4. Transfer the selected harness assets (`packages`, prescribed `services`,
   `controllers`) with the transfer tool (S9).
5. Stamp `HarnessManaged=true` and `HarnessPlace=<Name>` attributes for
   `check project`.

Shared folders then become Roblox Packages once (S11). Later places insert
them rather than recreating them. `places/`, `shared/`, `tests/<Place>/`,
`plugins/` and the `.roblox` marker's tree role are dropped. The marker itself
stays as the managed-project sentinel.

Manifest addition (optional; schema stays 1):

```json
{ "packages": { "ReplicatedStorage.Packages": { "id": 1234567890, "version": 7, "digest": "sha256:…" } } }
```

`digest` hashes the sorted `(instance path, script digest)` pairs. It holds no
source.

## Sharing across places with Roblox Packages (S11)

### How Packages behave (Creator docs, checked 2026-12-03)

- **Create.** Right-click → Convert to Package (UI only), and choose the owner
  then; ownership never transfers. A `PackageLink` child marks every copy, and
  scripts cannot create or move one. The first copy in a new place comes from
  the Toolbox (My Packages or Group Packages).
- **Modify.**
  - Scripts in an unmodified copy are read-only.
  - Unlocking or editing any descendant marks the whole copy modified and
    disables AutoUpdate until the copy is published or reverted.
  - Root rename and root transform are not modifications.
  - Places can be saved and published with a modified copy.
- **Publish.** Right-click → Publish to Package creates a version. The only
  scripted route, `AssetService:CreateAssetVersionAsync(root, Model, id,
  {IsPackage = true})`, works only "in locally loaded plugins", so publishing
  stays human (D10).
- **Propagate.**
  - AutoUpdate (`PackageLink.AutoUpdate`, RobloxScriptSecurity, so set in the
    UI) applies when a place opens in Studio, and only to unmodified top-level
    copies.
  - Update All saves the chosen places but does not publish them, and it skips
    modified copies.
  - Live servers change only when each place is republished.
- **Read access from `execute_luau`.** `PackageId` and `VersionNumber` are
  readable. `Status`, `ModifiedState` and `AutoUpdate` are RobloxScriptSecurity,
  and `PermissionLevel` is NotScriptable.
- **Nest.** Nested packages publish bottom-up, and AutoUpdate follows the
  top-level parent only. A service such as ServerScriptService cannot be a
  root; a Folder or script under it can.
- **Share.** Use & View and Edit levels apply to users, groups, roles and
  experiences, set in the Creator Dashboard.

Sources:
- https://create.roblox.com/docs/projects/assets/packages
- https://create.roblox.com/docs/reference/engine/classes/AssetService (`CreateAssetVersionAsync`)
- https://create.roblox.com/docs/reference/engine/classes/PackageLink
- Research notes with DevForum links and confidence tags:
  [studio-mcp-only-packages-research.md](studio-mcp-only-packages-research.md).
  Its first recommendation, keeping Git as the source of truth, is rejected
  because it breaks R1. Its Open Cloud routes are excluded (D12).

### Package layout

The package roots are the existing shared mount points, so no `require` path
changes:

| Root (Folder unless noted) | Holds | Packaged |
|---|---|---|
| `ReplicatedStorage.Packages` | Harness and vendored libraries, project packages | Yes, P1 |
| `ReplicatedStorage.Modules` | Shared modules | Yes, P2 |
| `ReplicatedStorage.Types` | Shared types | Yes, P3 |
| `ServerScriptService.Services` | Shared services, prescribed services | Yes, P4 |
| `ServerScriptService.Modules` | Shared server modules | Yes, P5 |
| `StarterPlayer.StarterPlayerScripts.Controllers` | Shared controllers, prescribed controllers | Yes, P6 |
| `ServerScriptService.Server` (Script), `StarterPlayerScripts.Client` (LocalScript) | Entry scripts | Yes, P7 and P8 (script roots) |
| `ServerScriptService.PlaceServices`, `StarterPlayerScripts.PlaceControllers` | Place-specific modules | No |
| `StarterPlayerScripts.PlaceChildren.{Effects,Gui,Updates}` | Place children grafted onto shared controllers at runtime (today's design) | No |
| `ServerScriptService.Tests`, `StarterPlayerScripts.Tests`, `TestSupport` | Specs and test kit | No |

Granularity (D3): use one top-level package per shared container. That is
eight human conversions per game, and one publish versions a container the way
one commit did. Per-module nesting is possible later where a module needs its
own release cadence. Nested AutoUpdate follows the parent, and every nested
package adds a human conversion. Per-place settings go in root attributes,
which are configuration defaults and not modifications.

### Workflow

1. **Create (once per game, human).** `studio organize` builds the first place.
   The developer runs Convert to Package on P1–P8 with the group or user owner,
   and enables AutoUpdate on each `PackageLink`. `harness packages record` then
   reads `PackageId` and `VersionNumber`, plus a content digest (a hash of
   per-script digests), into `manifest.json` under `packages`. Only numbers and
   hashes go in, so R1 holds.
2. **Add a place.** `studio organize --place <Name>` builds the place-specific
   folders. The developer inserts the shared roots from the Toolbox and enables
   AutoUpdate, and the harness verifies each parent and `PackageId`.
   `insert_asset` could replace the Toolbox step, but T7 was skipped, so
   whether it yields a linked copy is unknown.
3. **Edit.** Agents edit a copy with `multi_edit`, and the copy becomes
   modified. The harness can't read `ModifiedState`. It reports "changed since
   publish" by comparing the copy's live digest with the recorded digest.
4. **Publish (human, D10).** When checks pass, the developer runs Publish to
   Package. `harness packages record` then stores the new `VersionNumber` and
   digest. The harness never publishes package versions.
5. **Propagate and release.** Each other place opens in Studio (AutoUpdate) or
   gets Update All. A human then publishes each place, because `save_place`
   never publishes. `harness packages status` lists every mapped place's
   `VersionNumber` against the manifest.

### Checks (`check project` and `packages status`)

The check reports these states:
- `missing`: no linked copy at the root path
- `behind`: `VersionNumber` is lower than the manifest
- `changed`: the live digest differs from the published digest, so a publish or
  revert is pending
- `foreign`: `PackageId` is not in the manifest
- `place-code-in-package`: a place-specific module sits under a package root

It never writes `AutoUpdate` or `Status`, and never moves a `PackageLink`.

## Harness package transfer tool (S9)

`harness packages push <name|--all> --studio-id <id> [--parent <path>] [--replace]`

- **Basis.** github.com/rojo-rbx/rbx-dom: `rbx_dom_weak` 4.2.0 holds the
  instance tree, `rbx_binary` 3.0.1 writes `.rbxm`, and
  `rbx_reflection_database` supplies classes. It is the serializer behind Rojo,
  Lune and Remodel, it is Rust like the harness, and it needs no new toolchain
  binary.
- **Build.** Reads `packages/<Service>/…`:
  - a directory becomes a `Folder`, or a `ModuleScript` with children when it
    holds `init.luau` or `init.lua`
  - `X.luau` or `X.lua` becomes a `ModuleScript`, `X.server.luau` a `Script`,
    and `X.client.luau` a `LocalScript`
  - the root gets `HarnessPackage`, `HarnessRevision` (the submodule commit) and
    per-script `HarnessDigest` attributes

  This is the harness's package layout, not a sync convention. It is read only
  from `packages/` and `shared/test_support/`.
- **Transfer.** The `.rbxm` stays in memory. Base64 chunks of up to 4 MiB
  (half the 8 MiB input T1 verified) go out in successive `execute_luau` calls
  into `shared.__HarnessTransfer[<id>]`. A final call decodes it, runs
  `SerializationService:DeserializeInstancesAsync`, checks each script's digest,
  then parents into the target. The target must be absent unless `--replace`,
  which swaps through a backup inside the same call. The call then clears the
  slot. No file is written. Creator docs warn that third-party `.rbxm` is "at
  the user's own risk", and the digest check covers that. T5 moved Jest
  `_Index` (757 scripts, 119 Folders, 1.1 MB) in 0.45 s with every digest
  matching.
- **Not this tool's job.** It never pulls from Studio, never uploads assets,
  never writes `.rbxm` to disk or into a repository, and never syncs.

## Replacement map

| Area (inventory IDs) | Remove | Replace with |
|---|---|---|
| Argon supervisor, ports, serve, update (A001–A025, A029) | `src/argon.rs`, toolchain entries, `tools/bin/argon`, FAMILIES row | Nothing. `argon map` place verification moves into `studio map` (A186), which already exists. |
| Project files (A007–A010, A027–A036, A046, A050) | `*.project.json`, `default.project.json`, project resolver | Studio tree read through the Studio MCP client |
| Sourcemaps (A044–A057) | `argon sourcemap`, map cache, fingerprints | Companion plugin tree with virtual paths (D13) feeding the per-place luau-lsp |
| Overlapping tools (D14) | `find_function`, `find_type`, `type_check`, `source_read`, `types read`, `src/luau_symbols.rs`, `tools/luau_symbols/`, the `analyze` runner, the upstream luau-lsp download | `lsp_*` tools on the custom luau-lsp; Studio MCP `script_read` |
| File readers (A065–A117) | `collect`, file walks, path needles | `SourceSet` with instance-path scopes |
| File writers (A118–A138) | Scaffold trees, journals, PlayerData file writes | Studio batch writer, one call with in-call rollback |
| Digests vs disk (A140, A141, A145, A146) | `freshness` against files, `--digest-luau` | Freshness against live Studio digests |
| Packages on disk (A160–A178) | Symlink linking, PACKAGES.md, `owned_modules` disk scan | Transfer tool, `lsp_symbols`, header and type checks over the `SourceSet` |
| Setup and manifest (A182–A214) | Tree emission, folder gates, user-scope `roblox-new-game` copy | `studio organize`, manifest reuse, one canonical `rblx-new-game` |
| Docs and agents (A215–A269) | Argon, disk and path wording | Studio MCP and instance-path wording |
| Tests (A270–A311) | Disk project fixtures, Argon-gated cases | Fake Studio MCP transport fixtures (the pattern of `microprofiler-snapshot.luau` and `studio-stats.luau`) |

Kept as is because they are already Studio-native: `microprofiler_snapshot`,
`studio_stats`, the `profile_*` tools, `studio output` and `studio artifact`,
the `api` family, and the hot reload bridge.

## Cleanup

### Harness codebase

Delete:
- `src/argon.rs`
- `src/luau_check.rs` and `src/luau_check/map.rs` (the broker in `src/lsp/`
  replaces them)
- `src/luau_symbols.rs` and `tools/luau_symbols/`
- the resolver half of `src/source_digest.rs` (keep the FNV digest)
- symlink and `tree` code in `src/setup.rs`
- tree emission and `module --expand` in `src/scaffold.rs` (a ModuleScript in
  Studio holds children natively)
- the PACKAGES.md half of `src/docs.rs`
- the Argon and upstream luau-lsp entries in `src/toolchain.rs`, and
  `tools/bin/luau-lsp`
- `tests/mcp/project/`, `tests/fixtures/package_index/project/`, A273, A275,
  A277, A280–A282 and A297–A299

Then rewrite `shared/CORE.md` lines 6–8 and 30–31, the TOOLS.md Argon, Types,
docs, Checks, Bundled toolchain and MCP tool sections, the skills listed at A240–A256, and the agents at
A257–A266. Last, run `harness setup --harness` to regenerate `.agents/`,
`.codex/` and `.claude/`.

### Existing projects (`harness migrate studio`, S15)

This ships in the last harness release that still contains Argon. S12 then
deletes the command together with Argon, so R2 holds afterwards. The migration
is one-way and stops on the first failure:

1. **Parity.** With Argon still serving, every mapped script's Studio digest
   must equal disk. This is the last use of `--digest-luau`; the step ships
   inside the migrate command and is deleted with it later. A mismatch stops
   the migration until the developer resolves which side is right.
2. **Baseline.** `save_place` each place with notes `pre-studio-migration` to
   create a version history anchor.
3. **Stop sync.** Run `harness argon stop`, remove the `ports.json` entry and
   remove the Argon plugin from Studio. The plugin removal is human-only.
4. **Package.** Convert the shared folders to Roblox Packages in the first
   place, insert them in the rest and record the IDs in `manifest.json` (S11).
5. **Remove files.** `git rm` these paths, then commit:
   - `shared/src`, `places/*/src`, `tests/<Place>`
   - `*.project.json`, `default.project.json`, `sourcemap.json`
   - `PACKAGES.md`, `plugins/`
   - the `.gitignore` links block
6. **Guard.** Install the project pre-commit guard (S14) and run `check
   project`.

Old scripts stay in Git history (D8). The migration never rewrites history.

## Guards (S14)

1. **`check harness --case no-sync`.** Lands with S12. Fails when canonical
   sources contain `argon`, `rojo`, `.project.json`, `sourcemap`, `shared/src`,
   places/`, `Script Sync` or `InstanceFileSyncService`, including inside
   `tools/luau-lsp/LuauLSPCompanion.rbxmx`. `src/transfer.rs` is allow-listed
   for `init.luau` and `.server.luau`. `src/lsp/` is allow-listed for
   luau-lsp's `sourcemap` setting key, which it turns off. `proposals/` is
   excluded until this proposal is retired.
2. **Sentinel test.** A fake Studio transport serves scripts that contain a
   random sentinel. Every CLI command and MCP tool runs against it, with the
   broker and its luau-lsp children running, and the test fails if the
   sentinel appears under the project, `~/.cache/harness` or `TMPDIR`.
3. **`check project` file guard and pre-commit hook.** Both reject `*.lua`,
   `*.luau`, `*.rbxm(x)`, `*.rbxl(x)`, `sourcemap.json` and `*.project.json`
   outside the `rblx-harness` submodule.
4. **Place guard.** Writes and saves refuse Studio instances whose
   `list_roblox_studios` entry has `file` (a local `.rbxl`) instead of
   `persistedToCloud: true`.
5. **Hooks.** `PostToolUse` on `mcp__Roblox_Studio__multi_edit` runs `harness
   check studio --changed`, the gate that file-edit hooks ran before. It pushes
   the touched scripts to the broker and returns their diagnostics.
   `inspect session` redacts `script_read` and `multi_edit` payloads.

## Human-only steps

| When | Step | Why |
|---|---|---|
| Setup | Open each place cloud-saved; enable Team Create for multi-agent work | Local `.rbxl` files hold scripts on disk (D9) |
| Once per game | Convert to Package on P1–P8, choose the owner, enable AutoUpdate | `PackageUIService` and `AutoUpdate` are RobloxScriptSecurity |
| New place | Insert shared packages from the Toolbox; enable AutoUpdate | Scripts cannot create a `PackageLink`; `insert_asset` is untested (T7 skipped) |
| Each release | Publish to Package, then Update All or open each place, then publish each place | Package publish stays human (D10); `save_place` never publishes places |
| First plugin connection | Allow the companion plugin's HTTP requests to localhost when Studio asks | Plugin HTTP permissions belong to the user |
| Plugin installed or updated while Studio is open | Restart Studio, unless T10 shows a live reload | Studio may load local plugins only at start |
| Migration | Remove the old Studio sync plugin | Plugin management is outside the MCP |

## Implementation steps

| ID | Owner / paths | Change / contracts | Depends on | Acceptance / evidence | Status |
| --- | --- | --- | --- | --- | --- |
| S1 | `src/studio.rs` → `src/studio_link.rs` | Extract the Studio MCP client; add paged `read_sources(scope) -> SourceSet` (pages under 96 KiB; a truncated return is an error) and `apply_batch(batch)` (one commit call; text staged in `shared` past 8 MiB); per-call timeout and reconnect | T1 (passed) | Fake-transport tests; a 5,000-script place reads without a dropped connection | Implemented; fake-Studio tests pass, live Studio run pending |
| S2 | `src/source.rs`, `tests/` | `SourceSet` type with no disk API; sentinel test | S1 | Sentinel absent after the full command matrix | Implemented; fake-Studio tests pass, live Studio run pending |
| S3 | `src/checks.rs`, `tools/rule_host.luau`, all rule `lib.luau` | Loopback source host; instance-path scoping | S1, T3 (passed) | `check harness --case style` and the correctness and replication cases pass on fake-Studio fixtures | Implemented; fake-Studio tests pass, live Studio run pending |
| S4 | `src/lsp/` (broker, client, document sync), `src/mcp.rs` | `harness lsp serve`; per-place `luau-lsp lsp --studio-place-id`; `Source` comparison in `shared`; `lsp_diagnostics`, `lsp_symbols`, `lsp_navigate`, `lsp_inspect`, `lsp_edit`; `WorkspaceEdit`s through S5 | S1, S5, S16, S18, T9 | Every listed feature answers on a fixture place with the plugin connected; diagnostics match `luau-lsp analyze` on the T2 fixture; a human edit in Studio shows in the next request | Implemented; fake-Studio tests pass, live Studio run pending |
| S5 | `src/types.rs`, `src/checks.rs`, `src/scaffold/boilerplate.rs` | Batch writer with digest CAS and in-call rollback | S1 | Forced mid-batch failure leaves every script unchanged | Implemented; fake-Studio tests pass, live Studio run pending |
| S6 | `src/source_digest.rs`, `src/mcp.rs`, `src/scaffold.rs` | Freshness against Studio; spec creation in Studio | S1 | `test_decode` reports `stale` after a `multi_edit` | Implemented; fake-Studio tests pass, live Studio run pending |
| S7 | `src/studio.rs`, `tools/hot_reload/` | Stdin and MCP inputs; `--expected-digest` | S1 | Native studio cases pass without fixture files on disk | Implemented; fake-Studio tests pass, live Studio run pending |
| S8 | `src/docs.rs`, `src/offline.rs`, `src/coord.rs`, `src/mcp.rs` | WRIT20 and `studio census` over a `SourceSet`; `project_inspect` from the manifest plus `lsp_symbols`; session baselines | S1, S4 | `project_inspect` lists the fixture place's systems; `inspect diff` reports a `multi_edit` | Implemented; fake-Studio tests pass, live Studio run pending |
| S9 | `src/transfer.rs`, `Cargo.toml` (`rbx_dom_weak`, `rbx_binary`, `rbx_reflection_database`) | `packages push`, in-memory transfer only | T1, T5 (passed) | MicroProfiler and Jest `_Index` arrive with every digest matching | Implemented; fake-Studio tests pass, live Studio run pending |
| S10 | `src/scaffold.rs`, `src/setup.rs`, `src/project_gate.rs`, `shared/skills/rblx-new-game/` | Manifest-only emit; `studio organize`; Studio-based `check project` | S5, S9 | A new two-place game is organized from an existing schema-1 manifest | Implemented; fake-Studio tests pass, live Studio run pending |
| S11 | `src/packages.rs`, `manifest.json` `packages` | Package status, link and version checks; human-step prompts | S10, research | `check project` flags a place whose shared package is missing or behind | Implemented; fake-Studio tests pass, live Studio run pending |
| S12 | `src/argon.rs`, `src/migrate.rs`, `src/toolchain.rs`, `src/lib.rs`, tests | Remove Argon and the migrate command; enable guard 1 | S3–S11, S15–S18 | Build without Argon; no-sync case passes | Implemented; fake-Studio tests pass, live Studio run pending |
| S13 | `shared/`, `anthropic/`, `openai/`, `TOOLS.md`, `README.md` | Rewrite docs and agents; retire the user-scope skill copy | S12 | `docs tools --check` clean; no-sync case passes | Implemented; fake-Studio tests pass, live Studio run pending |
| S14 | `src/checks.rs`, `src/setup.rs` | Guards 2–5 (guard 1 lands in S12) | S2 | Each guard has a failing and a passing case | Implemented; fake-Studio tests pass, live Studio run pending |
| S15 | `src/migrate.rs` | `migrate studio` runbook, in the last Argon-bearing release | S10, S11, S14 | Dry run on a copy of a live project | Implemented; fake-Studio tests pass, live Studio run pending |
| S16 | `src/hooks.rs`, `src/setup.rs`, `src/toolchain.rs`, `tools/luau-lsp/` (tracked, with `SHA256SUMS`) | Session-start requirements 1–6; `SessionStart` hook; MCP-start check; remove the upstream luau-lsp download | None | A changed byte in either installed file triggers a reinstall; a damaged harness copy blocks; a second session reuses the broker | Implemented; fake-Studio tests pass, live Studio run pending |
| S17 | `src/luau_symbols.rs`, `tools/luau_symbols/`, `src/luau_check.rs`, `src/types.rs`, `src/mcp.rs`, `src/docs.rs`, WRIT48 | Remove the tools D14 lists; move header and typed-public checks to a Lute rule; retire WRIT48's unused-binding half after parity | S4 | `docs tools --check` clean; no tool, doc or skill names a removed tool | Implemented; fake-Studio tests pass, live Studio run pending |
| S18 | `tools/luau-lsp/LuauLSPCompanion.rbxmx` (custom build; its source is outside this repository) | Virtual `FilePaths` for every script; no `InstanceFileSyncService`; new hash in `SHA256SUMS` | D13 | T9 passes; guard 1 passes on the plugin | Implemented; fake-Studio tests pass, live Studio run pending |

## Decisions

| Item | Proposed choice | Approval needed |
| --- | --- | --- |
| D1 Type checker | The custom luau-lsp, one server per place, with the companion plugin (S4). Studio's checker can't be read. | Decided |
| D2 Rule engine | Keep Lute behind loopback now. Revisit LuauParser once it has a license and passes fixture parity, or a `full-moon` port. | Yes |
| D3 Package granularity | One top-level package per shared container (P1–P8); nest per module only on demand | Yes |
| D4 Transfer basis | rbx-dom crates over Lune: same language, no new binary | Yes |
| D5 Script baselines | Session memory in the `rblx_harness` MCP server; place version history stays a human view in Studio | Yes |
| D6 Studio Auto-Recovery | Out of scope for R1; no harness action | Decided |
| D7 Agent transcripts | Host-owned and outside R1; the harness never copies script payloads out of them | Yes |
| D8 Git history | Keep old scripts in history; R1 applies from migration forward | Decided |
| D9 Local `.rbxl` places | Refuse for writes and saves | Yes |
| D10 Package publish route | The developer clicks Publish to Package. The harness records versions and digests and never publishes. | Decided |
| D11 Package ownership | The universe's owner (the group for teams), chosen at Convert because it cannot change | Yes |
| D12 Open Cloud | Not used by the harness or its workflows | Decided |
| D13 Companion plugin paths | The plugin reports `studio/<escaped instance path>.luau` for every script and stops reading `InstanceFileSyncService`. Without a path per script, cross-script `require` types fail (T2), and the file-sync read conflicts with R2. | Yes, plugin owner |
| D14 Overlapping tools | Remove what luau-lsp or the Studio MCP already does: `find_function`, `find_type`, `type_check`, `source_read`, `types read`, the `luau_symbols` index, the `analyze` runner, the upstream luau-lsp download and the planned `module_index`. Keep what luau-lsp lacks: Lute rules, replication and performance checks, WRIT20, `api_access` security data, `types write` and `data-write`. | Principle decided; list needs approval |
| D15 Global install | `~/.local/bin/luau-lsp`, replaced on any hash mismatch; a different old file is kept as `luau-lsp.replaced-<sha8>` | Yes |

## Unresolved

| Question | Affected step | Resolution needed |
| --- | --- | --- |
| Does Studio MCP `insert_asset` with `assetType: "Package"` produce a linked copy? | S10, S11 | T7 skipped. The developer inserts from the Toolbox until it is tested. |
| Can users with Edit permission publish package versions in Team Create? | S11 | T6 skipped. The package owner publishes until it is tested. |
| In Team Create, do `multi_edit` and `UpdateSourceAsync` write to collaborative Drafts or straight to live source? | S1, S5 | Not tested. The batch writer's post-write digest readback refuses a mismatch. |
| Why did one T1 output call hang for 180 s while Studio exited cleanly? | S1 | Unknown. Keep per-call timeouts and reconnect, and treat a timed-out write as unknown until a digest readback. |
| Does luau-lsp serve `didOpen` documents at the plugin's virtual paths, with cross-script `require` types? | S4, S18 | T9, after the plugin change |
| Does the per-request `Source` comparison stay near 0.1 s on a 10 MB place? | S4 | T9 |
| Does Studio load a replaced local plugin file without a restart? | S16 | T10 |
| Roblox API hover text needs a documentation database (`--docs`), which the harness does not ship. | S4 | Supply one, or hover shows types and Moonwave comments only |
| Only a macOS arm64 luau-lsp build is supplied. | S16 | A build and hash for each other platform, or those platforms block |

## Pre-implementation tests

T4 and T8 tested Open Cloud and were removed with it (D12).

| ID / question | Decision / broadest useful test | Stopping condition | Evidence / state |
| --- | --- | --- | --- |
| T1 What `execute_luau` payload in and out survives? | Chunk size for S1 and S9: send 16 KiB to 8 MiB code strings; return 64 KiB and 256 KiB strings | Largest size that succeeds 10 of 10 times | Passed. Input: 8 MiB succeeded 10 of 10 times (0.07–0.16 s). Output: 64 KiB returned whole; 256 KiB came back as 100,015 characters ending in `... (truncated)`, a silent 100,000-character cap. One output call hung 180 s while Studio exited cleanly. Team Create half skipped. |
| T2 Does in-memory luau-lsp type `require`? | D1: a fixture with cross-module types; variants `$/plugin/full` only, virtual instance map only, and both | Same diagnostics as `analyze` with a sourcemap, or a documented gap | Passed with the instance map: diagnostics identical to `analyze`. `$/plugin/full` alone reported `Unknown require`. |
| T3 Can the Lute loopback host handle large inputs? | S3 design: 3,000 scripts, about 10 MB, one run | Under 2× the current file-based wall time | Passed: 3,000 scripts (8.3 MB) in about 1.03× the file-based time, identical findings |
| T5 Does the `rbx_binary` `.rbxm` deserialize in Studio? | S9: build Jest `_Index`, push in chunks, compare digests | All digests match | Passed: 757 of 757 script digests matched, plus 119 Folders; 1.1 MB in 0.45 s end to end (decode 0.06 s, deserialize 0.007 s); nothing parented, nothing on disk |
| T6 Can an Edit-permission collaborator publish? | S11 team workflow: a second account with Edit runs Publish to Package on a scratch package in Team Create | A version is created, or publishing turns out to be owner-only | Skipped by user decision; the owner publishes (D10) |
| T7 Does `insert_asset` link? | S10 bootstrap: insert the scratch package by ID | A `PackageLink` with the right `PackageId` appears | Skipped by user decision; Toolbox inserts |
| T9 Does the per-place server work from the plugin tree and broker documents? | D13 and S4: the S18 plugin on the T2 fixture place; call every listed feature; time the `Source` comparison on a 10 MB place | Every feature answers, diagnostics match `analyze`, and the comparison takes under 0.2 s | Pending; needs the S18 plugin build |
| T10 Does Studio reload a replaced plugin file? | S16 restart prompt: replace `LuauLSPCompanion.rbxmx` while Studio runs | The new build runs without a restart, or a restart stays required | Pending |
