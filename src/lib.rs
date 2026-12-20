pub mod api;
pub mod buffer;
pub mod checks;
pub mod coord;
mod diagnostics_mcp;
pub mod doc_links;
pub mod docs;
pub mod gates;
pub mod guards;
pub mod hooks;
pub mod lsp;
mod mcp;
pub mod offline;
pub mod organize;
pub mod packages;
pub mod profile;
pub mod project_gate;
pub mod scaffold;
pub mod session;
pub mod session_start;
pub mod setup;
pub mod source;
pub mod source_digest;
mod spill;
pub mod studio;
pub mod studio_link;
pub mod studio_place;
pub mod studio_session;
pub mod studio_tree;
pub mod studio_write;
pub mod toolchain;
pub mod transfer;
pub mod types;
pub mod verify;

use anyhow::{ensure, Context, Result};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Command families: name, purpose and usage lines. `--help` and `harness docs tools` read it.
pub(crate) const FAMILIES: &[(&str, &str, &[&str])] = &[
    (
        "api",
        "Look up Roblox API access, inventories and engine behavior.",
        &[
            "harness api access <class>",
            "harness api inventory <class>",
            "harness api behavior <topic>",
            "harness api batch access <class> behavior <topic>",
            "harness api --sync",
            "harness api --emit-globals",
        ],
    ),
    (
        "types",
        "Apply type and data edits to Studio scripts in one batch.",
        &[
            "harness types write --request-file <file> --studio-id <id>",
            "harness types write --request - --studio-id <id>",
        ],
    ),
    (
        "data-write",
        "Edit one paired PlayerData default and development value.",
        &["harness data-write <Key.Path> --default <literal> --dev <literal> --studio-id <id>"],
    ),
    (
        "check",
        "Check Studio scripts, the project scaffold and index, or the harness itself.",
        &[
            "harness check studio (--changed | --studio-id <id> --path <instance path>...) [--only <families>] [--new-only] [--summary]",
            "harness check studio --studio-id <id> --invariants <json|->",
            "harness check style [--fix] --studio-id <id> --path <instance path>...",
            "harness check project [--studio-id <id>]",
            "harness check harness [--list] [--case <match>]",
        ],
    ),
    (
        "docs",
        "Write the harness entries of TOOLS.md.",
        &["harness docs tools [--check]"],
    ),
    (
        "inspect",
        "Show changed files or Studio scripts, compare worktrees and audit session usage.",
        &[
            "harness inspect diff --path <path> [--overlap]",
            "harness inspect diff --studio [--place <name>] [--key <owner>]",
            "harness inspect diff --left <file|rev:path> --right <file|rev:path> [--tokens]",
            "harness inspect session --project <project> --output <stem>",
        ],
    ),
    (
        "coord",
        "Reserve, renew and release file and Studio write scopes across agents and worktrees.",
        &[
            "harness coord begin --owner <id> --path <path> [--parent <id>]",
            "harness coord begin --owner <id> --place-id <id> --instance <path> [--parent <id>]",
            "harness coord begin --owner <id> --drive [--parent <id>]",
            "harness coord check [--owner <id> --lease <n>] [--path <path>] [--overlap]",
            "harness coord end --owner <id> --lease <n>",
        ],
    ),
    (
        "profile",
        "Print Script Profiler capture Luau and read historical test results.",
        &[
            "harness profile luau --emit-harness <server|client|both> [--seconds <n>] [--frequency <hz>]",
            "harness profile results <log> --historical",
        ],
    ),
    (
        "studio",
        "Generate Studio source, hot reload and output commands, run test sessions, and boot, map, organize or back up places.",
        &[
            "harness studio source snapshot --side <side> --path <json>",
            "harness studio source persist --studio-id <id> --path <json> --expected-digest <digest> --source <text|-> | --pairs <json|->",
            "harness studio reload <action> --side <side> --session <id> [--path <json>]",
            "harness studio reload invoke --side <side> --session <id> --path <json> --method|--function <name> [--args <json|->] [--wait <seconds>]",
            "harness studio reload result --side <side> --session <id> --request <id> [--wait <seconds>]",
            "harness studio output --studio-id <id> --side <side> --script <name> --run <id> --wait <seconds>",
            "harness studio artifact --studio-id <id> --driver <path> --run <id> --out <file> [--side <side>]",
            "harness studio boot [--place <name>] [--play-seconds <n>] [--console-log <file>]",
            "harness studio map <Name> [--studio-id <id>]",
            "harness studio census [--studio-id <id>] | clean",
            "harness studio organize --place <Name> [--studio-id <id>]",
            "harness studio session start --studio-id <id> --clients <n> --enable <LIVE name> [--args <json>] [--timeout <s>]",
            "harness studio session keepalive|end --studio-id <id> [--for <s>]",
            "harness studio wait --studio-id <id> --path <path> --attribute <name> --timeout <s> [--side <side>]",
            "harness studio sessions [--end <editpid>]",
            "harness studio window --pid <pid> --expect-title <title> --size <W>x<H>",
            "harness studio backup <path>... --label <text> --studio-id <id>",
            "harness studio checkpoint save|restore|compare --label <text> [--path <path>...] --studio-id <id>",
            "harness studio models push <file.rbxm> --parent <path> [--replace] --studio-id <id>",
            "harness studio models pull <path> --out <file.rbxm> --studio-id <id>",
            "harness studio attributes audit|remove --path <path>... [--unread] [--keep <name>] --studio-id <id>",
        ],
    ),
    (
        "packages",
        "Push harness packages into Studio, and record and check the game's Roblox Packages.",
        &[
            "harness packages list",
            "harness packages push <name|--all> --studio-id <id> [--parent <path>] [--replace]",
            "harness packages push [<name>] --git <rev>:<dir> --parent <path> --studio-id <id> [--replace]",
            "harness packages record --place <Name> [--studio-id <id>] [--replace-id]",
            "harness packages status [--place <Name> | --all] [--studio-id <id>]",
        ],
    ),
    (
        "scaffold",
        "Record new-game answers, install the harness dependency and create test drivers.",
        &[
            "harness scaffold project <status|answer|emit>",
            "harness scaffold dependency <status|init|setup>",
            "harness scaffold module --help",
        ],
    ),
    (
        "setup",
        "Install harness rules, indexes and MCP registration into a project or this checkout.",
        &[
            "harness setup --project <project> (--from-state | --manifest <file>)",
            "harness setup --harness",
            "harness setup permissions [--install | --relink]",
            "harness setup codex-permissions",
        ],
    ),
    (
        "hook",
        "Run harness lifecycle hooks for agent hosts.",
        &[
            "harness hook coord",
            "harness hook session-start",
            "harness hook pre-commit",
            "harness hook spill-guard [--mcp-cmd <cmd>]",
            "harness hook drive",
        ],
    ),
    (
        "lsp",
        "Run the per-project luau-lsp broker for Studio places and query its tools.",
        &[
            "harness lsp serve [--idle-seconds <n>] [--studio-cmd <cmd>]",
            "harness lsp status",
            "harness lsp stop",
            "harness lsp query <diagnostics|symbols|navigate|inspect|edit> [--args <json>]",
        ],
    ),
    (
        "mcp",
        "Serve the project tools to agents over stdio.",
        &["harness [--root <project>] mcp", "harness mcp --list"],
    ),
];

fn help() -> String {
    let names: Vec<_> = FAMILIES.iter().map(|(name, ..)| *name).collect();
    format!(
        "Roblox domain tools. Native shell, search, editing, and Git remain available.\n\nUsage: harness [--root PROJECT] FAMILY [ACTION] [ARGS...]\n       harness --version\n\nFamilies: {}\n\nWithout --root, or with an empty one, the root is the nearest folder above the shell's folder that holds AGENTS.md and manifest.json.\nRun `harness FAMILY --help` for a family's commands.\n",
        names.join(", ")
    )
}

/// Families whose own parsers lack a family-level help screen.
const SHARED_HELP: &[&str] = &[
    "api", "types", "check", "docs", "profile", "studio", "scaffold", "hook", "packages",
];

pub(crate) fn family_help(family: &str) -> Option<String> {
    let (name, purpose, usage) = FAMILIES.iter().find(|(name, ..)| *name == family)?;
    let mut text = format!("{purpose}\n\nUsage:\n");
    for line in *usage {
        text.push_str(&format!("  {line}\n"));
    }
    text.push_str(&format!(
        "\nPut --root before `{name}`. Each command prints its flags when they are wrong.\n"
    ));
    Some(text)
}

pub(crate) fn project_file(root: &Path, name: &str) -> Result<PathBuf> {
    project_file_with_limit(root, name, 8 * 1024 * 1024)
}

pub(crate) fn project_file_with_limit(root: &Path, name: &str, limit: u64) -> Result<PathBuf> {
    let path = Path::new(name);
    ensure!(
        !name.is_empty()
            && path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
        "use a project-relative file path without '..'"
    );
    let file = root
        .join(path)
        .canonicalize()
        .with_context(|| format!("cannot resolve {name}"))?;
    ensure!(
        file.starts_with(root),
        "path resolves outside the project root"
    );
    let info = fs::metadata(&file)?;
    ensure!(info.is_file(), "expected a regular file: {name}");
    ensure!(
        info.len() <= limit,
        "file exceeds {} MiB: {name}",
        limit / (1024 * 1024)
    );
    Ok(file)
}

pub(crate) fn open_project_file(
    root: &Path,
    name: &str,
    limit: u64,
) -> Result<(PathBuf, fs::File)> {
    let path = project_file_with_limit(root, name, limit)?;
    let directory = cap_std::fs::Dir::open_ambient_dir(root, cap_std::ambient_authority())?;
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = directory
        .open_with(path.strip_prefix(root)?, &options)?
        .into_std();
    let info = file.metadata()?;
    ensure!(
        info.is_file() && info.len() <= limit,
        "expected a regular project file within the size limit"
    );
    Ok((path, file))
}

/// Save a result too large to return inline; returns its project-relative path.
pub(crate) fn save_report(root: &Path, stem: &str, value: &serde_json::Value) -> Result<String> {
    let project = cap_std::fs::Dir::open_ambient_dir(root, cap_std::ambient_authority())?;
    project.create_dir_all(".harness/reports")?;
    let name = format!(".harness/reports/{stem}-{}.json", uuid::Uuid::new_v4());
    project.write(&name, serde_json::to_vec_pretty(value)?)?;
    Ok(name)
}

pub(crate) fn relative_source_path(root: &Path, file: &Path) -> Result<String> {
    let relative = file
        .strip_prefix(root)
        .context("path is outside the project")?;
    Ok(relative
        .iter()
        .map(|part| part.to_str().context("source path is not UTF-8"))
        .collect::<Result<Vec<_>>>()?
        .join("/"))
}

fn is_help(value: &std::ffi::OsStr) -> bool {
    value == "--help" || value == "-h"
}

/// The version line: package version, the harness commit the binary was built from (`+dirty`
/// when its sources differed) and the build time in UTC.
pub fn version() -> String {
    let built = env!("HARNESS_BUILT")
        .parse::<i64>()
        .ok()
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .map_or("unknown".to_string(), |t| {
            t.format("%Y-%m-%dT%H:%M:%SZ").to_string()
        });
    format!(
        "harness {} ({}, built {built})",
        env!("CARGO_PKG_VERSION"),
        env!("HARNESS_COMMIT")
    )
}

fn is_harness_checkout(dir: &Path) -> bool {
    dir.join("shared/CORE.md").is_file() && dir.join("openai/config/project.toml").is_file()
}

/// The project root for a shell folder: the nearest folder at or above `cwd` that holds both
/// AGENTS.md and manifest.json. A harness checkout found first is its own root, and with
/// neither the folder itself is the root.
pub fn find_root(cwd: &Path) -> PathBuf {
    for dir in cwd.ancestors() {
        if dir.join("AGENTS.md").is_file() && dir.join("manifest.json").is_file() {
            return dir.to_path_buf();
        }
        if is_harness_checkout(dir) {
            return dir.to_path_buf();
        }
    }
    cwd.to_path_buf()
}

pub fn run<I>(args: I) -> anyhow::Result<i32>
where
    I: IntoIterator<Item = OsString>,
{
    let mut args: Vec<OsString> = args.into_iter().collect();
    if args.first().is_some_and(|arg| is_help(arg)) || args.is_empty() {
        print!("{}", help());
        return Ok(0);
    }

    if args.len() == 1 && (args[0] == "--version" || args[0] == "-V") {
        println!("{}", version());
        return Ok(0);
    }

    // An empty --root, such as an unset ${CLAUDE_PROJECT_DIR} in a hook, finds the root too.
    let mut root = None;
    let index = 0;
    while index < args.len() {
        let token = args[index].to_string_lossy();
        if token == "--root" {
            let value = args
                .get(index + 1)
                .ok_or_else(|| anyhow::anyhow!("--root needs a path"))?;
            root = Some(PathBuf::from(value)).filter(|p| !p.as_os_str().is_empty());
            args.drain(index..=index + 1);
        } else if let Some(value) = token.strip_prefix("--root=") {
            root = Some(PathBuf::from(value)).filter(|p| !p.as_os_str().is_empty());
            args.remove(index);
        } else {
            break;
        }
    }
    let root = match root {
        Some(root) => root,
        None => find_root(&std::env::current_dir()?),
    };
    if args.is_empty() {
        print!("{}", help());
        return Ok(0);
    }
    let root = root
        .canonicalize()
        .map_err(|error| anyhow::anyhow!("project root is unavailable: {error}"))?;
    if !root.is_dir() {
        anyhow::bail!("project root is not a directory: {}", root.display());
    }
    let family = args[0].to_string_lossy().into_owned();
    args.remove(0);
    std::env::set_current_dir(&root)?;
    studio_place::resolve(&root, &family, &mut args)?;
    if args.len() == 1 && is_help(&args[0]) && SHARED_HELP.contains(&family.as_str()) {
        print!("{}", family_help(&family).unwrap_or_default());
        return Ok(0);
    }

    let code = match family.as_str() {
        "mcp" => {
            if args.len() == 1 && is_help(&args[0]) {
                println!("Usage: harness [--root PROJECT] mcp\n       harness mcp --list\n\nServe project tools over stdio. --list prints the server instructions and each tool's\ndescription, input and output schemas and hints as JSON.");
                return Ok(0);
            }
            if args.len() == 1 && args[0] == "--list" {
                println!("{}", serde_json::to_string_pretty(&mcp::listing())?);
                return Ok(0);
            }
            anyhow::ensure!(args.is_empty(), "usage: harness [--root PROJECT] mcp [--list]");
            mcp::serve(root)?
        }
        "api" => api::run(&args)?,
        "types" => types::run(&args)?,
        "data-write" => match studio_write::StudioTarget::take_from(&mut args)? {
            Some(target) => studio_write::run_data(&target, &args)?,
            None => {
                println!("data_write: REFUSED\n\nPlayerData lives in Studio; pass --studio-id <id>");
                2
            }
        },
        "check" => match args.first().and_then(|value| value.to_str()) {
            Some("harness") => verify::run(&args[1..])?,
            Some("project") => {
                let mut forwarded = vec![
                    OsString::from("--project-root"),
                    root.as_os_str().to_owned(),
                ];
                forwarded.extend(args.drain(1..));
                project_gate::run(&forwarded)?
            }
            Some("style") => checks::run_style(&args[1..])?,
            Some("studio") => checks::studio::run(&root, &args[1..])?,
            _ => checks::run(&root, &args)?,
        },
        "inspect" => {
            if args.first().is_some_and(|value| value == "session") {
                session::run(&args[1..])?
            } else {
                offline::run_inspect(&args)?
            }
        }
        "coord" => coord::run(&args)?,
        "profile" => profile::run(&args)?,
        "studio" => studio::run(&args)?,
        "packages" => transfer::run(&args)?,
        "scaffold" => scaffold::run(&args)?,
        "setup" => setup::run(&args)?,
        "hook" => hooks::run(&args)?,
        "docs" => docs::run(&root, &args)?,
        "lsp" => lsp::run(&root, &args)?,
        other => anyhow::bail!("unknown command family '{other}'\n{}", help()),
    };
    Ok(code)
}
