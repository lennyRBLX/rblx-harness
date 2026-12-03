use crate::{gates, project_file, toolchain};
use anyhow::{bail, ensure, Context, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Position after the last match of a page.
#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SymbolCursor {
    score: u32,
    path: String,
    first: usize,
    first_column: usize,
}

/// Project region to search, by the folder that holds it.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Scope {
    /// `ReplicatedStorage/Packages`, without vendored `_Index` sources.
    Packages,
    /// `ReplicatedStorage/Modules` and `ServerScriptService/Modules`.
    Modules,
    /// `ReplicatedStorage/Types`.
    Types,
    /// `ServerScriptService/Services` and `PlaceServices`.
    Services,
    /// `StarterPlayerScripts/Controllers` and `PlaceControllers`.
    Controllers,
}

impl Scope {
    fn folders(self) -> &'static [&'static str] {
        match self {
            Scope::Packages => &["/ReplicatedStorage/Packages/"],
            Scope::Modules => &[
                "/ReplicatedStorage/Modules/",
                "/ServerScriptService/Modules/",
            ],
            Scope::Types => &["/ReplicatedStorage/Types/"],
            Scope::Services => &[
                "/ServerScriptService/Services/",
                "/ServerScriptService/PlaceServices/",
            ],
            Scope::Controllers => &[
                "/StarterPlayerScripts/Controllers/",
                "/StarterPlayerScripts/PlaceControllers/",
            ],
        }
    }

    pub(crate) fn holds(self, path: &str) -> bool {
        let path = format!("/{path}");
        self.folders().iter().any(|folder| path.contains(folder))
            && !(matches!(self, Scope::Packages) && path.contains("/_Index/"))
    }
}

/// How much of each match to return.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Detail {
    /// Name, kind, path and line range.
    Names,
    /// Names plus the first sentence of the doc comment.
    Summaries,
    /// Names plus the signature and the doc comment.
    Signatures,
    /// Signatures plus up to 2,400 characters of source.
    Source,
}

impl Detail {
    fn key(self) -> &'static str {
        match self {
            Detail::Names => "names",
            Detail::Summaries => "summaries",
            Detail::Signatures => "signatures",
            Detail::Source => "source",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindFunction {
    /// Project-relative .lua or .luau script to search. Required with line; omit to search the
    /// whole project.
    pub path: Option<String>,
    /// One-based line, such as a stack frame's; returns the innermost function holding it.
    #[schemars(range(min = 1))]
    pub line: Option<usize>,
    /// Function or method name, qualified (Inventory:Add) or short (Add).
    #[schemars(length(min = 1, max = 1024))]
    pub name: Option<String>,
    /// Plain words for the job, such as "round a number to a step". Ranks name, doc comment and
    /// body terms.
    #[schemars(length(min = 1, max = 1024))]
    pub description: Option<String>,
    /// Limit a project-wide search to one region. Not with path.
    pub scope: Option<Scope>,
    /// Fields per match. Default source with line, otherwise signatures.
    pub detail: Option<Detail>,
    /// The next_cursor from the previous page; repeat the other fields unchanged.
    pub cursor: Option<SymbolCursor>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindType {
    /// Project-relative script whose type declarations to list or filter.
    pub path: Option<String>,
    /// Case-insensitive declaration name, local or exported.
    #[schemars(length(min = 1, max = 1024))]
    pub name: Option<String>,
    /// Limit a project-wide name search to one region. Not with path.
    pub scope: Option<Scope>,
    /// Fields per match. Default signatures.
    pub detail: Option<Detail>,
    /// The next_cursor from the previous page; repeat the other fields unchanged.
    pub cursor: Option<SymbolCursor>,
}

/// One function or type declaration.
#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SymbolMatch {
    /// Qualified name, such as Inventory:Add; `<anonymous>` for an unnamed function.
    name: String,
    /// Project-relative script path.
    path: String,
    /// `function`, `type_alias` or `type_function`.
    kind: String,
    /// First line of the declaration, one-based.
    first: usize,
    /// Last line, inclusive.
    last: usize,
    first_column: usize,
    end_column: usize,
    /// Rank; higher matches the query better.
    score: u32,
    /// Whether a type is exported. Absent for functions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exported: Option<bool>,
    /// First sentence of the doc comment, with summaries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// Parameters and return annotation, or the type declaration, with signatures or source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signature: Option<String>,
    /// Doc comment above the declaration, up to 320 characters, with signatures or source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    doc: Option<String>,
    /// Source, up to 2,400 characters, with source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// False when text stops short of the declaration's end; read the rest with source_read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text_complete: Option<bool>,
}

/// A script the search could not read.
#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Skipped {
    path: String,
    reason: String,
}

/// One page of up to 20 matches, best first.
#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SymbolPage {
    matches: Vec<SymbolMatch>,
    /// Matches across all pages.
    total: usize,
    /// Scripts parsed.
    scanned: usize,
    /// Up to 20 unreadable scripts.
    skipped: Vec<Skipped>,
    skipped_count: usize,
    /// True when more matches follow; pass next_cursor for them.
    truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next_cursor: Option<SymbolCursor>,
}

/// One public function of a module.
#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct PublicFunction {
    pub name: String,
    pub first: usize,
    pub typed: bool,
    pub signature: String,
    #[serde(default)]
    pub doc: Option<String>,
}

/// A module's header, public functions and exported types.
#[derive(Deserialize, Serialize, Clone)]
pub(crate) struct ModuleSummary {
    pub path: String,
    pub module: String,
    #[serde(default)]
    pub header: Option<String>,
    pub functions: Vec<PublicFunction>,
    pub types: Vec<String>,
}

pub(crate) fn find_function(root: &Path, q: FindFunction) -> Result<SymbolPage> {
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
    let default = if q.line.is_some() {
        Detail::Source
    } else {
        Detail::Signatures
    };
    let detail = q.detail.unwrap_or(default).key();
    let query = json!({"kind":"function","line":q.line,"name":q.name,"description":q.description,"cursor":q.cursor,"detail":detail});
    search(root, q.path.as_deref(), q.scope, query)
}

pub(crate) fn find_type(root: &Path, q: FindType) -> Result<SymbolPage> {
    ensure!(
        q.path.is_some() || q.name.is_some(),
        "supply a script path or a type name"
    );
    let detail = q.detail.unwrap_or(Detail::Signatures).key();
    search(
        root,
        q.path.as_deref(),
        q.scope,
        json!({"kind":"type","name":q.name,"cursor":q.cursor,"detail":detail}),
    )
}

/// Summarize project-relative scripts: header, public functions and exported types.
pub(crate) fn modules(root: &Path, paths: &[String]) -> Result<Vec<ModuleSummary>> {
    #[derive(Deserialize)]
    struct Reply {
        modules: Vec<ModuleSummary>,
        skipped: Vec<Skipped>,
    }
    let files = paths
        .iter()
        .map(|path| {
            Ok(Script {
                path: path.clone(),
                file: root.join(path),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let reply: Reply = serde_json::from_value(run_index(
        &json!({"files": files, "query": {"kind": "module"}, "scoped": false, "oversized": []}),
    )?)
    .context("invalid Luau module summary")?;
    if let Some(first) = reply.skipped.first() {
        bail!("cannot parse {}: {}", first.path, first.reason);
    }
    Ok(reply.modules)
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

// Linked harness packages live in the skipped rblx-harness checkout; search them where linked.
fn harness_package(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root)
        .is_ok_and(|p| p.starts_with("rblx-harness/packages"))
}

fn scripts(root: &Path, scoped: Option<&str>, scope: Option<Scope>) -> Result<Vec<Script>> {
    if let Some(path) = scoped {
        let file = project_file(root, path)?;
        ensure!(is_script(&file), "expected a .lua or .luau script");
        return Ok(vec![script(root, file)?]);
    }
    let mut pending = vec![root.to_owned()];
    let mut dirs = BTreeSet::new();
    let mut files = BTreeMap::new();
    while let Some(dir) = pending.pop() {
        if !dirs.insert(dir.clone()) {
            continue;
        }
        for entry in fs::read_dir(&dir).with_context(|| format!("cannot list {}", dir.display()))? {
            let entry = entry?;
            let link = entry.path();
            let mut path = link.clone();
            let ty = entry.file_type()?;
            if ty.is_symlink() {
                // Resolve each link before entering a directory or opening a file. Canonical
                // identity also prevents duplicate output and recursion through ancestor links.
                path = match path.canonicalize() {
                    Ok(p) if p.starts_with(root) => p,
                    _ => continue,
                };
                if !harness_package(root, &path)
                    && path.strip_prefix(root)?.ancestors().any(skip_dir)
                {
                    continue;
                }
            }
            if path.is_dir() {
                if !skip_dir(&path) {
                    pending.push(path);
                }
            } else if is_script(&path) && path.is_file() {
                // Report a linked file at its project path, once per target.
                let shown = if ty.is_symlink() { link } else { path.clone() };
                files.entry(path).or_insert(shown);
            }
        }
    }
    let mut shown: Vec<PathBuf> = files.into_values().collect();
    shown.sort();
    shown.dedup();
    let mut found = Vec::new();
    for file in shown {
        let script = Script {
            path: crate::relative_source_path(root, &file)?,
            file,
        };
        if scope.is_none_or(|scope| scope.holds(&script.path)) {
            found.push(script);
        }
    }
    Ok(found)
}

fn search(
    root: &Path,
    scoped: Option<&str>,
    scope: Option<Scope>,
    mut query: Value,
) -> Result<SymbolPage> {
    ensure!(
        scoped.is_none() || scope.is_none(),
        "scope filters a project-wide search; omit it when path names one script"
    );
    query.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    for key in ["name", "description"] {
        if let Some(text) = query[key].as_str() {
            ensure!(
                !text.trim().is_empty() && text.len() <= 1024,
                "{key} must contain 1 to 1024 bytes of search text"
            );
        }
    }
    let mut files = scripts(root, scoped, scope)?;
    let mut omitted = BTreeSet::new();
    for entry in &files {
        if fs::metadata(&entry.file)?.len() > 8 * 1024 * 1024 {
            omitted.insert(entry.path.clone());
        }
    }
    files.retain(|file| !omitted.contains(&file.path));
    let page = run_index(
        &json!({"files": files, "query": query, "scoped":scoped.is_some(), "oversized": omitted}),
    )?;
    serde_json::from_value(page).context("invalid Luau symbol index response")
}

fn run_index(request: &Value) -> Result<Value> {
    let manifest = tempfile::NamedTempFile::new()?;
    serde_json::to_writer(manifest.as_file(), request)?;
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
