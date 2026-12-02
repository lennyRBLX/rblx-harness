pub mod api;
pub mod argon;
pub mod buffer;
pub mod checks;
pub mod coord;
mod diagnostics_mcp;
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
pub mod studio;
pub mod toolchain;
pub mod types;
pub mod verify;

use anyhow::{ensure, Context, Result};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

const HELP: &str = "Roblox domain tools. Native shell, search, editing, and Git remain available.\n\nUsage: harness [--root PROJECT] FAMILY [ACTION] [ARGS...]\n\nFamilies: api, types, data-write, check, inspect, coord, profile, studio, argon, scaffold, setup, hook, mcp\n";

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
        print!("{HELP}");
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
        print!("{HELP}");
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
        other => anyhow::bail!("unknown command family '{other}'\n{HELP}"),
    };
    Ok(code)
}
