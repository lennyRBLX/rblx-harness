//! Studio-layout guards: the project file rule shared by `check project` and the git pre-commit
//! hook that studio-mode setup installs. Scripts live in Studio only, so a Studio-layout
//! project holds no Luau source, model, place, sourcemap or sync project file outside the
//! `rblx-harness` submodule and dot folders.
use anyhow::{bail, Context, Result};
use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

/// File names the Studio layout keeps out of the project.
const FORBIDDEN_SUFFIXES: [&str; 7] = [
    ".lua",
    ".luau",
    ".rbxm",
    ".rbxmx",
    ".rbxl",
    ".rbxlx",
    ".project.json",
];
const BEGIN: &str = "# BEGIN rblx-harness file guard";
const END: &str = "# END rblx-harness file guard";
/// Where an earlier user hook moves when the guard is installed; the guard runs it first.
const CHAINED: &str = "pre-commit.local";

/// True when `relative` (a project- or repository-relative path) is a file the Studio layout
/// rejects. Folders named `rblx-harness` or starting with `.` are exempt.
pub fn rejected(relative: &Path) -> bool {
    let components: Vec<Component> = relative.components().collect();
    let Some((last, folders)) = components.split_last() else {
        return false;
    };
    if folders.iter().any(|c| match c {
        Component::Normal(name) => {
            let name = name.to_string_lossy();
            name == "rblx-harness" || name.starts_with('.')
        }
        _ => false,
    }) {
        return false;
    }
    let name = last.as_os_str().to_string_lossy().to_ascii_lowercase();
    name == "sourcemap.json" || FORBIDDEN_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// Project-relative files under `root` that `rejected` names, sorted.
pub fn project_files(root: &Path) -> Vec<String> {
    walkdir::WalkDir::new(root)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            e.depth() == 0
                || !(e.file_type().is_dir()
                    && (e.file_name() == "rblx-harness"
                        || e.file_name().to_string_lossy().starts_with('.')))
        })
        .filter_map(Result::ok)
        .filter(|e| !e.file_type().is_dir())
        .filter_map(|e| {
            let relative = e.path().strip_prefix(root).ok()?;
            rejected(relative).then(|| relative.display().to_string())
        })
        .collect()
}

fn git(root: &Path, args: &[&str]) -> Result<Option<String>> {
    let output = match Command::new("git").current_dir(root).args(args).output() {
        Ok(output) => output,
        Err(_) => return Ok(None),
    };
    if !output.status.success() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8(output.stdout)?))
}

/// What `install_precommit` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Precommit {
    /// The hook now runs the guard; `chained` names a user hook it runs first.
    Installed { hook: PathBuf, chained: bool },
    /// The hook already ran the guard with the same command.
    Current { hook: PathBuf },
    /// `root` is not the top level of a git work tree; nothing was written.
    NoRepository,
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn guard_block(exe: &Path) -> String {
    let exe = shell_quote(&exe.to_string_lossy());
    format!(
        "{BEGIN}\n\
         # Scripts live in Studio; reject staged script, model, place and sync files.\n\
         hooks=$(dirname -- \"$0\")\n\
         if [ -x \"$hooks/{CHAINED}\" ]; then \"$hooks/{CHAINED}\" \"$@\" || exit $?; fi\n\
         if [ -x {exe} ]; then exec {exe} hook pre-commit; fi\n\
         if command -v harness >/dev/null 2>&1; then exec harness hook pre-commit; fi\n\
         echo 'rblx-harness file guard: harness not found; rerun harness setup' >&2\n\
         exit 1\n\
         {END}\n"
    )
}

/// Installs the git pre-commit hook that rejects staged files `rejected` names. An existing
/// user hook moves to `pre-commit.local` and runs first; an earlier guard is replaced. Unless
/// `root` is the top level of a git work tree nothing is written.
pub fn install_precommit(root: &Path) -> Result<()> {
    let root = root.canonicalize()?;
    install_precommit_with(&root, &crate::setup::project_executable(&root)?).map(|_| ())
}

/// `install_precommit` with an explicit harness executable; returns what changed.
pub fn install_precommit_with(root: &Path, exe: &Path) -> Result<Precommit> {
    let top = git(root, &["rev-parse", "--show-toplevel"])?
        .and_then(|top| fs::canonicalize(top.trim()).ok());
    if top.is_none() || top != fs::canonicalize(root).ok() {
        return Ok(Precommit::NoRepository);
    }
    let Some(hooks) = git(root, &["rev-parse", "--git-path", "hooks"])? else {
        return Ok(Precommit::NoRepository);
    };
    let hooks = root.join(hooks.trim());
    fs::create_dir_all(&hooks).with_context(|| format!("create {}", hooks.display()))?;
    let hook = hooks.join("pre-commit");
    let chained_path = hooks.join(CHAINED);
    let mut wanted = format!("#!/bin/sh\n{}", guard_block(exe));
    let mut chained = false;
    if let Ok(meta) = fs::symlink_metadata(&hook) {
        let current = fs::read_to_string(&hook).unwrap_or_default();
        // An earlier guard: replace its block and keep any lines around it.
        if let (Some(start), Some(end)) = (current.find(BEGIN), current.find(END)) {
            if start < end {
                let end =
                    end + END.len() + usize::from(current[end + END.len()..].starts_with('\n'));
                wanted = format!(
                    "{}{}{}",
                    &current[..start],
                    guard_block(exe),
                    &current[end..]
                );
            }
        }
        if current == wanted {
            return Ok(Precommit::Current { hook });
        }
        if !current.contains(BEGIN) {
            if fs::symlink_metadata(&chained_path).is_ok() {
                bail!(
                    "pre-commit: both {} and {} exist; merge them, then rerun setup",
                    hook.display(),
                    chained_path.display()
                )
            }
            if !meta.is_file() && !meta.file_type().is_symlink() {
                bail!("pre-commit: {} is not a file", hook.display())
            }
            fs::rename(&hook, &chained_path)?;
            chained = true;
        }
    }
    chained |= chained_path.is_file();
    fs::write(&hook, &wanted)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755))?;
    }
    Ok(Precommit::Installed { hook, chained })
}

/// `harness hook pre-commit`: rejects staged additions, copies, modifications and renames
/// that `rejected` names, relative to the repository top level. Exit 1 blocks the commit.
pub fn run_precommit(root: &Path) -> Result<i32> {
    let Some(top) = git(root, &["rev-parse", "--show-toplevel"])? else {
        bail!("pre-commit: not inside a git work tree")
    };
    let top = PathBuf::from(top.trim());
    let staged = git(
        &top,
        &[
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--diff-filter=ACMR",
        ],
    )?
    .context("pre-commit: git diff --cached failed")?;
    let found: Vec<&str> = staged
        .split('\0')
        .filter(|p| !p.is_empty() && rejected(Path::new(p)))
        .collect();
    if found.is_empty() {
        return Ok(0);
    }
    eprintln!("rblx-harness file guard: the Studio layout keeps scripts in Studio only.");
    for path in &found {
        eprintln!("file guard: {path}");
    }
    eprintln!("Unstage these files (git restore --staged <file>) and keep the scripts in Studio.");
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rule_names_script_model_place_and_sync_files() {
        for path in [
            "src/a.luau",
            "a.lua",
            "Model.rbxm",
            "x/Model.RBXMX",
            "Place.rbxl",
            "Place.rbxlx",
            "sourcemap.json",
            "default.project.json",
            "deep/dir/sourcemap.json",
        ] {
            assert!(rejected(Path::new(path)), "{path}");
        }
        for path in [
            "manifest.json",
            "README.md",
            "rblx-harness/src/a.luau",
            "vendor/rblx-harness/x.rbxm",
            ".agents/bin/a.luau",
            "a/.cache/sourcemap.json",
            "luau.md",
        ] {
            assert!(!rejected(Path::new(path)), "{path}");
        }
    }
}
