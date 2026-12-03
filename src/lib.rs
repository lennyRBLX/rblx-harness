pub mod api;
pub mod argon;
pub mod buffer;
pub mod checks;
pub mod coord;
mod diagnostics_mcp;
pub mod docs;
pub mod gates;
pub mod hooks;
mod luau_check;
mod luau_symbols;
mod mcp;
pub mod offline;
pub mod profile;
pub mod project_gate;
pub mod scaffold;
pub mod session;
pub mod setup;
pub mod source_digest;
pub mod studio;
pub mod toolchain;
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
        "Find consumers of changed owner types and apply journaled type and data edits.",
        &[
            "harness types read --affected <git_ref>",
            "harness types write --request-file <file>",
            "harness types write --request -",
        ],
    ),
    (
        "data-write",
        "Edit one paired PlayerData default and development value.",
        &["harness data-write <Key.Path> --default <literal> --dev <literal>"],
    ),
    (
        "check",
        "Check selected source, the project scaffold and indexes, or the harness itself.",
        &[
            "harness check source [--only correctness,replication,style,performance] <path>...",
            "harness check style --fix <path>...",
            "harness check project",
            "harness check harness [--list] [--case <match>]",
        ],
    ),
    (
        "docs",
        "Write the harness entries of TOOLS.md and the PACKAGES.md module index.",
        &[
            "harness docs tools [--check]",
            "harness docs packages [--check]",
        ],
    ),
    (
        "inspect",
        "Show changed files, compare worktrees and audit session usage.",
        &[
            "harness inspect diff --path <path> [--overlap]",
            "harness inspect session --project <project> --output <stem>",
        ],
    ),
    (
        "coord",
        "Reserve, renew and release write scopes across agents and worktrees.",
        &[
            "harness coord begin --owner <id> --path <path> [--parent <id>]",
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
        "Generate Studio source, hot reload and output commands, and boot or map places.",
        &[
            "harness studio source <snapshot|persist> --side <side> --path-file <file> --output <file>",
            "harness studio reload <action> --side <side> --session <id> --output <file>",
            "harness studio output --studio-id <id> --side <side> --script <name> --run <id> --wait <seconds>",
            "harness studio boot [--project <name>] [--play-seconds <n>] [--console-log <file>]",
            "harness studio map | census | clean",
        ],
    ),
    (
        "argon",
        "Serve places through Argon and record developer-confirmed place mappings.",
        &[
            "harness argon ensure [--project <name> --port <port>]",
            "harness argon status",
            "harness argon stop",
            "harness argon map <name> <place_id>",
        ],
    ),
    (
        "scaffold",
        "Record new-game answers, install the harness dependency and expand modules.",
        &[
            "harness scaffold project <status|answer|emit>",
            "harness scaffold dependency <status|init|setup>",
            "harness scaffold module --help",
        ],
    ),
    (
        "setup",
        "Install harness rules, links, indexes and MCP registration into a project or this checkout.",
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
        &["harness hook coord"],
    ),
    (
        "mcp",
        "Serve the project tools to agents over stdio.",
        &["harness [--root <project>] mcp"],
    ),
];

fn help() -> String {
    let names: Vec<_> = FAMILIES.iter().map(|(name, ..)| *name).collect();
    format!(
        "Roblox domain tools. Native shell, search, editing, and Git remain available.\n\nUsage: harness [--root PROJECT] FAMILY [ACTION] [ARGS...]\n\nFamilies: {}\n\nRun `harness FAMILY --help` for a family's commands.\n",
        names.join(", ")
    )
}

/// Families whose own parsers lack a family-level help screen.
const SHARED_HELP: &[&str] = &[
    "api", "types", "check", "docs", "profile", "studio", "scaffold", "hook",
];

fn family_help(family: &str) -> Option<String> {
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

pub fn run<I>(args: I) -> anyhow::Result<i32>
where
    I: IntoIterator<Item = OsString>,
{
    let mut args: Vec<OsString> = args.into_iter().collect();
    if args.first().is_some_and(|arg| is_help(arg)) || args.is_empty() {
        print!("{}", help());
        return Ok(0);
    }

    let mut root = std::env::current_dir()?;
    let index = 0;
    while index < args.len() {
        let token = args[index].to_string_lossy();
        if token == "--root" {
            let value = args
                .get(index + 1)
                .ok_or_else(|| anyhow::anyhow!("--root needs a path"))?;
            root = PathBuf::from(value);
            args.drain(index..=index + 1);
        } else if let Some(value) = token.strip_prefix("--root=") {
            root = PathBuf::from(value);
            args.remove(index);
        } else {
            break;
        }
    }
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
    if args.len() == 1 && is_help(&args[0]) && SHARED_HELP.contains(&family.as_str()) {
        print!("{}", family_help(&family).unwrap_or_default());
        return Ok(0);
    }

    let code = match family.as_str() {
        "mcp" => {
            if args.len() == 1 && is_help(&args[0]) {
                println!("Usage: harness [--root PROJECT] mcp\n\nServe project tools over stdio.");
                return Ok(0);
            }
            anyhow::ensure!(args.is_empty(), "usage: harness [--root PROJECT] mcp");
            mcp::serve(root)?
        }
        "api" => api::run(&args)?,
        "types" => types::run(&args)?,
        "data-write" => checks::run_data(&args)?,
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
            _ => checks::run(&args)?,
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
        "argon" => argon::run(&args)?,
        "scaffold" => scaffold::run(&args)?,
        "setup" => setup::run(&args)?,
        "hook" => hooks::run(&args)?,
        "docs" => docs::run(&root, &args)?,
        other => anyhow::bail!("unknown command family '{other}'\n{}", help()),
    };
    Ok(code)
}
