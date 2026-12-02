use crate::{gates, project_file, toolchain};
use anyhow::{bail, ensure, Context, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SymbolCursor {
    score: u32,
    path: String,
    first: usize,
    first_column: usize,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindFunction {
    /// Optional project-relative .lua or .luau script. Required for a line lookup.
    pub path: Option<String>,
    /// Find the innermost function(s) containing this one-based line.
    #[schemars(range(min = 1))]
    pub line: Option<usize>,
    /// Function or method name, qualified (Inventory:Add) or short (Add).
    pub name: Option<String>,
    /// Words describing the function's job. Matches names, doc comments and body terms.
    pub description: Option<String>,
    /// For the next page, repeat this query and supply the returned next_cursor.
    pub cursor: Option<SymbolCursor>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindType {
    /// List or filter type aliases and type functions in this project-relative script.
    pub path: Option<String>,
    /// Case-insensitive type declaration name, including local and exported declarations.
    pub name: Option<String>,
    /// For the next page, repeat this query and supply the returned next_cursor.
    pub cursor: Option<SymbolCursor>,
}

pub(crate) fn find_function(root: &Path, q: FindFunction) -> Result<Value> {
    ensure!(
        [q.line.is_some(), q.name.is_some(), q.description.is_some()]
            .into_iter()
            .filter(|yes| *yes)
            .count()
            == 1,
        "supply exactly one of line, name, or description"
    );
    if let Some(line) = q.line {
        ensure!(
            line > 0 && q.path.is_some(),
            "line must be positive and requires a script path"
        );
    }
    let query = json!({"kind":"function","line":q.line,"name":q.name,"description":q.description,"cursor":q.cursor});
    search(root, q.path.as_deref(), query)
}

pub(crate) fn find_type(root: &Path, q: FindType) -> Result<Value> {
    ensure!(
        q.path.is_some() || q.name.is_some(),
        "supply a script path or a type name"
    );
    search(
        root,
        q.path.as_deref(),
        json!({"kind":"type","name":q.name,"cursor":q.cursor}),
    )
}

fn is_script(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("lua") || s.eq_ignore_ascii_case("luau"))
}

fn skip_dir(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|s| s.to_str()),
        Some(
            ".git"
                | ".codex"
                | ".claude"
                | ".agents"
                | ".serena"
                | "node_modules"
                | "target"
                | "rblx-harness"
        )
    )
}

#[derive(Serialize)]
struct Script {
    path: String,
    file: PathBuf,
}

fn script(root: &Path, file: PathBuf) -> Result<Script> {
    let path = crate::relative_source_path(root, &file)?;
    Ok(Script { path, file })
}

fn scripts(root: &Path, scoped: Option<&str>) -> Result<Vec<Script>> {
    if let Some(path) = scoped {
        let file = project_file(root, path)?;
        ensure!(is_script(&file), "expected a .lua or .luau script");
        return Ok(vec![script(root, file)?]);
    }
    let mut pending = vec![root.to_owned()];
    let mut dirs = BTreeSet::new();
    let mut files = BTreeSet::new();
    while let Some(dir) = pending.pop() {
        if !dirs.insert(dir.clone()) {
            continue;
        }
        for entry in fs::read_dir(&dir).with_context(|| format!("cannot list {}", dir.display()))? {
            let entry = entry?;
            let mut path = entry.path();
            let ty = entry.file_type()?;
            if ty.is_symlink() {
                // Resolve each link before entering a directory or opening a file. Canonical
                // identity also prevents duplicate output and recursion through ancestor links.
                path = match path.canonicalize() {
                    Ok(p) if p.starts_with(root) => p,
                    _ => continue,
                };
                if path.strip_prefix(root)?.ancestors().any(skip_dir) {
                    continue;
                }
            }
            if path.is_dir() {
                if !skip_dir(&path) {
                    pending.push(path);
                }
            } else if is_script(&path) && path.is_file() {
                files.insert(path);
            }
        }
    }
    files.into_iter().map(|path| script(root, path)).collect()
}

fn search(root: &Path, scoped: Option<&str>, mut query: Value) -> Result<Value> {
    query.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    for key in ["name", "description"] {
        if let Some(text) = query[key].as_str() {
            ensure!(
                !text.trim().is_empty() && text.len() <= 1024,
                "{key} must contain 1 to 1024 bytes of search text"
            );
        }
    }
    let mut files = scripts(root, scoped)?;
    let mut omitted = BTreeSet::new();
    for entry in &files {
        if fs::metadata(&entry.file)?.len() > 8 * 1024 * 1024 {
            omitted.insert(entry.path.clone());
        }
    }
    files.retain(|file| !omitted.contains(&file.path));
    let manifest = tempfile::NamedTempFile::new()?;
    serde_json::to_writer(
        manifest.as_file(),
        &json!({"files": files, "query": query, "scoped":scoped.is_some(), "oversized": omitted}),
    )?;
    let output = Command::new(toolchain::pinned_tool("lute")?)
        .arg("run")
        .arg(gates::harness_root().join("tools/luau_symbols/index.luau"))
        .arg(manifest.path())
        .current_dir(gates::harness_root())
        .output()
        .context("cannot launch Luau parser; install the harness's pinned Lute toolchain")?;
    if !output.status.success() {
        bail!(
            "Luau symbol search failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    serde_json::from_slice(&output.stdout).context("invalid Luau symbol index response")
}
