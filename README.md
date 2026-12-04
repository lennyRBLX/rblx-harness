# rblx-harness

Set up this repository for Codex and Claude Code. Rust 1.89+ and Cargo are
required. Project scripts live only in Roblox Studio places and Roblox Packages;
agents read and edit them through the Roblox Studio MCP.

## This checkout

Install the command from the repository root, then initialize this checkout:

```sh
./tools/cargo-clean.sh install --path . --locked
harness setup --harness
```

The command installs skills and agents for both hosts. Codex uses `.agents/skills`,
`.codex/agents`, and `AGENTS.md`. Claude Code uses `.claude/skills`,
`.claude/agents`, and `CLAUDE.md`, which imports `AGENTS.md`.

Both setup modes install pinned Lute 1.0.0 in `tools/bin` and verify the
downloaded archive's SHA-256. Automatic binaries are available for macOS arm64,
Linux arm64/x86_64, and Windows x86_64. Other targets use a matching `lute`
already on `PATH`.

Project setup, Claude Code's `SessionStart` hook and the `rblx_harness` MCP
server install the custom luau-lsp from `tools/luau-lsp/` to
`~/.local/bin/luau-lsp` and its companion plugin to the Roblox Plugins folder.
Only a macOS arm64 build is supplied.

## Existing project

From a project root with this repository at `rblx-harness` and a `manifest.json`,
run:

```sh
rblx-harness/tools/cargo-clean.sh install --path . --locked
harness setup --project . --from-state
```

Setup refreshes the shared rules in `AGENTS.md` and creates a project `TOOLS.md`
if missing. Claude Code imports the same rules. Then, with each cloud-saved
place open in Studio, run `harness studio organize --place <Place>`; it builds
the folders and entry scripts and pushes the selected harness assets.

The `packages` asset pushes MicroProfiler to `ReplicatedStorage.Packages.MicroProfiler`.
See the [profile tools](TOOLS.md#profile) for capture and analysis.

## Build cleanup

Use `./tools/cargo-clean.sh` instead of `cargo` for this checkout, for example
`./tools/cargo-clean.sh build` or `./tools/cargo-clean.sh run -- check harness`.
The wrapper runs from the repository root and automatically runs `cargo clean`
after the command finishes, including failures. It respects `CARGO_TARGET_DIR`
and `--target-dir`. Installed executables remain available; binaries and caches
under the build directory are removed, so subsequent builds recompile.
Direct `cargo` commands bypass this wrapper and do not automatically clean.
