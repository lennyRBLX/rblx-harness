//! Generated indexes: the harness entries of a project's TOOLS.md, from command help and the MCP
//! tool list, and PACKAGES.md, from module headers, public signatures and the vendored list.

use crate::luau_symbols::{self, ModuleSummary};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

const TOOLS_BEGIN: &str = "<!-- BEGIN rblx-harness tools -->";
const TOOLS_END: &str = "<!-- END rblx-harness tools -->";
const PACKAGES: &str = "PACKAGES.md";
const VENDORED: &str = "packages/vendored.json";

/// MCP tool groups in the order an agent meets them; the server instructions use the same order.
const TOOL_GROUPS: &[(&str, &[&str])] = &[
    (
        "Find code",
        &[
            "find_function",
            "find_type",
            "source_read",
            "project_inspect",
        ],
    ),
    ("Create code", &["write_boilerplate"]),
    ("Check code", &["type_check", "performance_audit"]),
    ("Engine facts", &["api_access"]),
    (
        "Test results",
        &["test_decode", "test_compare", "debug_console"],
    ),
    (
        "Live profiling",
        &["microprofiler_snapshot", "studio_stats"],
    ),
    (
        "Saved profiles",
        &[
            "profile_frames",
            "profile_flamegraph",
            "script_hotspots",
            "profile_memory",
            "microprofiler_scopes",
        ],
    ),
];

/// Shared module regions under each `src/` root: folder, side.
const REGIONS: &[(&str, &str)] = &[
    ("ReplicatedStorage/Packages", "shared"),
    ("ReplicatedStorage/Modules", "shared"),
    ("ReplicatedStorage/Types", "shared"),
    ("ServerScriptService/Modules", "server"),
];

pub fn run(root: &Path, args: &[OsString]) -> Result<i32> {
    let words: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
    let check = words.iter().any(|w| w == "--check");
    let unknown: Vec<_> = words.iter().skip(1).filter(|w| *w != "--check").collect();
    if !unknown.is_empty() {
        bail!("unrecognized argument: {}", unknown[0]);
    }
    let (name, stale) = match words.first().map(|w| w.as_ref()) {
        Some("tools") if check => ("TOOLS.md", tools_drift(root)?),
        Some("tools") => ("TOOLS.md", write_tools(root)?),
        Some("packages") if check => (PACKAGES, packages_drift(root)?),
        Some("packages") => (PACKAGES, write_packages(root)?),
        _ => bail!("usage: harness docs <tools|packages> [--check]"),
    };
    if check {
        println!("docs|{}|{name}", if stale { "STALE" } else { "CURRENT" });
        return Ok(if stale { 2 } else { 0 });
    }
    println!("docs|{}|{name}", if stale { "WRITTEN" } else { "CURRENT" });
    Ok(0)
}

fn first_sentence(text: &str) -> String {
    let bytes = text.as_bytes();
    let end = (0..bytes.len())
        .find(|&i| bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_whitespace))
        .map_or(text.len(), |i| i + 1);
    text[..end].split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

/// Path prefix of the harness checkout as seen from the project root.
fn harness_prefix(root: &Path) -> &'static str {
    if root.join("rblx-harness").exists() {
        "rblx-harness/"
    } else {
        ""
    }
}

/// The managed block: the `harness` CLI entry and the MCP tool entry.
pub(crate) fn tools_block(root: &Path) -> String {
    let prefix = harness_prefix(root);
    let mut out = format!(
        "{TOOLS_BEGIN}\n## harness\n\n`{prefix}src/` · R / S / N · Roblox setup and development.\n\n| Cmd | Effect |\n|---|---|\n"
    );
    for (name, purpose, _) in crate::FAMILIES {
        out.push_str(&format!(
            "| `harness {name} --help` | {} |\n",
            cell(purpose)
        ));
    }
    out.push_str(&format!(
        "\n- Put `--root <project>` before the family. Help lists each family's commands; the [harness reference]({prefix}TOOLS.md) holds flags and limits.\n- Regenerate this entry with `harness docs tools`.\n\n## rblx_harness MCP\n\n`{prefix}src/mcp.rs` · R / S · Project tools served to agents.\n\n| Group | Tool | Use |\n|---|---|---|\n"
    ));
    let described: BTreeMap<_, _> = crate::mcp::tools().into_iter().collect();
    for (group, names) in TOOL_GROUPS {
        for name in *names {
            let description = described.get(*name).map_or("", String::as_str);
            out.push_str(&format!(
                "| {group} | `{name}` | {} |\n",
                cell(&first_sentence(description))
            ));
        }
    }
    out.push_str(&format!(
        "\n- Paths are project-relative. Long results page or save under `.harness/reports/`.\n- Shared modules are indexed in [PACKAGES.md]({PACKAGES}).\n{TOOLS_END}"
    ));
    out
}

/// TOOLS.md with the managed block in place: replacing the markers, else a hand-written
/// `## harness` entry, else appended.
fn tools_document(root: &Path) -> Result<String> {
    let path = root.join("TOOLS.md");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let block = tools_block(root);
    if existing.contains(TOOLS_BEGIN) || existing.contains(TOOLS_END) {
        let (Some(a), Some(b)) = (existing.find(TOOLS_BEGIN), existing.find(TOOLS_END)) else {
            bail!("TOOLS.md has malformed harness tools markers");
        };
        if existing.matches(TOOLS_BEGIN).count() != 1 || b < a {
            bail!("TOOLS.md has malformed harness tools markers");
        }
        return Ok(format!(
            "{}{block}{}",
            &existing[..a],
            &existing[b + TOOLS_END.len()..]
        ));
    }
    let heading = regex::Regex::new(r"(?m)^## harness[ \t]*$")?;
    if let Some(m) = heading.find(&existing) {
        let rest = &existing[m.end()..];
        let end = regex::Regex::new(r"(?m)^## ")?
            .find(rest)
            .map_or(existing.len(), |next| m.end() + next.start());
        let after = existing[end..].trim_start_matches('\n');
        let gap = if after.is_empty() { "\n" } else { "\n\n" };
        return Ok(format!("{}{block}{gap}{after}", &existing[..m.start()]));
    }
    let base = if existing.trim().is_empty() {
        "# Tools\n".to_string()
    } else {
        existing.trim_end().to_string()
    };
    Ok(format!("{base}\n\n{block}\n"))
}

pub(crate) fn write_tools(root: &Path) -> Result<bool> {
    let document = tools_document(root)?;
    let path = root.join("TOOLS.md");
    if fs::read_to_string(&path).ok().as_deref() == Some(document.as_str()) {
        return Ok(false);
    }
    fs::write(&path, document).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(true)
}

fn tools_drift(root: &Path) -> Result<bool> {
    Ok(fs::read_to_string(root.join("TOOLS.md")).ok() != Some(tools_document(root)?))
}

/// Vendored summaries by module path under `packages/`, such as
/// `ReplicatedStorage/Packages/Signal`. A folder key covers its whole folder.
pub(crate) fn vendored(root: &Path) -> Result<BTreeMap<String, String>> {
    let local = root.join("rblx-harness").join(VENDORED);
    let path = if local.is_file() {
        local
    } else {
        crate::gates::harness_root().join(VENDORED)
    };
    let value: Value = serde_json::from_str(
        &fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?,
    )
    .with_context(|| format!("invalid {}", path.display()))?;
    let map = value
        .as_object()
        .with_context(|| format!("{} must hold an object", path.display()))?;
    map.iter()
        .map(|(key, text)| {
            let text = text
                .as_str()
                .with_context(|| format!("{key}: summary must be a string"))?;
            Ok((key.clone(), text.to_string()))
        })
        .collect()
}

/// The vendored key covering a module path under a region, if any.
fn vendored_key<'a>(keys: &'a BTreeMap<String, String>, module: &str) -> Option<&'a String> {
    keys.keys()
        .find(|key| module == key.as_str() || module.starts_with(&format!("{key}/")))
}

/// A module path under `src/` without its extension or `/init`, such as
/// `ReplicatedStorage/Packages/Blood`.
fn module_key(under_src: &str) -> String {
    let stem = under_src
        .strip_suffix(".luau")
        .or_else(|| under_src.strip_suffix(".lua"))
        .unwrap_or(under_src);
    stem.strip_suffix("/init").unwrap_or(stem).to_string()
}

fn is_module(name: &str) -> bool {
    (name.ends_with(".luau") || name.ends_with(".lua"))
        && !name.ends_with(".spec.luau")
        && !name.ends_with(".server.luau")
        && !name.ends_with(".client.luau")
}

struct Entry {
    /// Project-relative path to read.
    path: String,
    side: &'static str,
    /// Module path under `src/`.
    key: String,
}

/// Source roots: `shared/src` and each `places/*/src`.
fn source_roots(root: &Path) -> Vec<PathBuf> {
    let mut roots = vec![root.join("shared/src")];
    if let Ok(places) = fs::read_dir(root.join("places")) {
        let mut places: Vec<_> = places.flatten().map(|e| e.path().join("src")).collect();
        places.sort();
        roots.extend(places);
    }
    roots.into_iter().filter(|p| p.is_dir()).collect()
}

/// One entry per top-level module of each region: a script, or a folder's init.
fn entries(root: &Path) -> Result<Vec<Entry>> {
    let mut found = Vec::new();
    for src in source_roots(root) {
        for (region, side) in REGIONS {
            let dir = src.join(region);
            let Ok(items) = fs::read_dir(&dir) else {
                continue;
            };
            let mut items: Vec<_> = items.flatten().collect();
            items.sort_by_key(|e| e.file_name());
            for item in items {
                let name = item.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || name == "_Index" {
                    continue;
                }
                let path = item.path();
                let file = if path.is_dir() {
                    match ["init.luau", "init.lua"]
                        .iter()
                        .map(|n| path.join(n))
                        .find(|p| p.is_file())
                    {
                        Some(init) => init,
                        None => continue,
                    }
                } else if is_module(&name) {
                    path
                } else {
                    continue;
                };
                let relative = crate::relative_source_path(root, &file)?;
                let under = crate::relative_source_path(&src, &file)?;
                found.push(Entry {
                    path: relative,
                    side,
                    key: module_key(&under),
                });
            }
        }
    }
    Ok(found)
}

fn api_names(summary: &ModuleSummary) -> String {
    let mut names: Vec<String> = summary
        .functions
        .iter()
        .map(|f| {
            f.name
                .rsplit([':', '.'])
                .next()
                .unwrap_or(&f.name)
                .to_string()
        })
        .collect();
    names.extend(summary.types.iter().map(|t| format!("type {t}")));
    names.dedup();
    if names.len() > 12 {
        names.truncate(12);
        names.push("…".into());
    }
    names.join(", ")
}

/// PACKAGES.md: one line per shared module and public type module.
pub(crate) fn packages_document(root: &Path) -> Result<String> {
    let entries = entries(root)?;
    let vendored = vendored(root)?;
    let owned: Vec<String> = entries
        .iter()
        .filter(|e| vendored_key(&vendored, &e.key).is_none())
        .map(|e| e.path.clone())
        .collect();
    let summaries: BTreeMap<String, ModuleSummary> = luau_symbols::modules(root, &owned)?
        .into_iter()
        .map(|s| (s.path.clone(), s))
        .collect();
    let mut out = String::from(
        "# Packages\n\nShared modules and public types. Generated by `harness docs packages` from module headers, public signatures and the harness's vendored list; do not edit. Check here and search with `find_function` (`scope`, `detail`) before writing a helper.\n\n| Module | Side | Path | Purpose | API |\n|---|---|---|---|---|\n",
    );
    for entry in &entries {
        let name = entry.key.rsplit('/').next().unwrap_or(&entry.key);
        let (purpose, api) = match vendored_key(&vendored, &entry.key) {
            Some(key) => (vendored[key].clone(), "vendored".to_string()),
            None => match summaries.get(&entry.path) {
                Some(summary) => (
                    summary
                        .header
                        .clone()
                        .unwrap_or_else(|| "(no header)".into()),
                    api_names(summary),
                ),
                None => ("(unread)".into(), String::new()),
            },
        };
        out.push_str(&format!(
            "| {name} | {} | `{}` | {} | {} |\n",
            entry.side,
            entry.path,
            cell(&purpose),
            cell(&api)
        ));
    }
    Ok(out)
}

pub(crate) fn write_packages(root: &Path) -> Result<bool> {
    let document = packages_document(root)?;
    let path = root.join(PACKAGES);
    if fs::read_to_string(&path).ok().as_deref() == Some(document.as_str()) {
        return Ok(false);
    }
    fs::write(&path, document).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(true)
}

fn packages_drift(root: &Path) -> Result<bool> {
    Ok(fs::read_to_string(root.join(PACKAGES)).ok() != Some(packages_document(root)?))
}

/// Harness-owned modules linked into the project: Luau files under `shared/src` whose target is
/// in the project's harness `packages/` and outside the vendored list.
fn owned_modules(root: &Path) -> Result<Vec<String>> {
    let packages = root.join("rblx-harness/packages");
    let Ok(packages) = packages.canonicalize() else {
        return Ok(Vec::new());
    };
    let vendored = vendored(root)?;
    let mut owned = Vec::new();
    let src = root.join("shared/src");
    for entry in walkdir::WalkDir::new(&src)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
    {
        let name = entry.file_name().to_string_lossy();
        if !entry.file_type().is_symlink() || !is_module(&name) {
            continue;
        }
        let Ok(target) = entry.path().canonicalize() else {
            continue;
        };
        let Ok(under) = target.strip_prefix(&packages) else {
            continue;
        };
        let key = module_key(&under.to_string_lossy().replace('\\', "/"));
        if key.split('/').any(|part| part == "_Index") || vendored_key(&vendored, &key).is_some() {
            continue;
        }
        owned.push(crate::relative_source_path(root, entry.path())?);
    }
    Ok(owned)
}

/// `harness check project` findings: stale indexes, and harness-owned modules without a header
/// or with untyped public functions.
pub fn check(root: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    match tools_drift(root) {
        Ok(true) => errors.push(
            "index drift: TOOLS.md harness entries are stale; run `harness docs tools`".into(),
        ),
        Ok(false) => {}
        Err(e) => errors.push(format!("index: TOOLS.md: {e:#}")),
    }
    match packages_drift(root) {
        Ok(true) => {
            errors.push("index drift: PACKAGES.md is stale; run `harness docs packages`".into())
        }
        Ok(false) => {}
        Err(e) => errors.push(format!("index: PACKAGES.md: {e:#}")),
    }
    let summaries = owned_modules(root).and_then(|paths| luau_symbols::modules(root, &paths));
    match summaries {
        Ok(summaries) => {
            for summary in summaries {
                if summary.header.is_none() {
                    errors.push(format!(
                        "module header is absent: {} (start with a one-sentence `--` comment)",
                        summary.path
                    ));
                }
                for function in summary.functions.iter().filter(|f| !f.typed) {
                    errors.push(format!(
                        "public function is untyped: {}:{} {} (annotate every parameter and the return)",
                        summary.path, function.first, function.name
                    ));
                }
            }
        }
        Err(e) => errors.push(format!("modules: {e:#}")),
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mcp_tool_has_one_group() {
        let grouped: Vec<_> = TOOL_GROUPS.iter().flat_map(|(_, t)| t.iter()).collect();
        let listed = crate::mcp::tools();
        assert_eq!(grouped.len(), listed.len());
        for (name, description) in listed {
            assert!(grouped.iter().any(|t| **t == name), "{name} has no group");
            assert!(description.starts_with("Use "), "{name}: {description}");
        }
    }

    #[test]
    fn server_instructions_fit_the_client_limit() {
        assert!(crate::mcp::INSTRUCTIONS.len() <= 4096);
        for (group, tools) in TOOL_GROUPS {
            assert!(crate::mcp::INSTRUCTIONS.contains(group), "{group}");
            for tool in *tools {
                assert!(crate::mcp::INSTRUCTIONS.contains(tool), "{tool}");
            }
        }
    }

    #[test]
    fn module_keys_drop_extensions_and_init() {
        assert_eq!(
            module_key("ReplicatedStorage/Packages/Blood/init.luau"),
            "ReplicatedStorage/Packages/Blood"
        );
        assert_eq!(
            module_key("ReplicatedStorage/Packages/Signal.luau"),
            "ReplicatedStorage/Packages/Signal"
        );
        let keys = BTreeMap::from([("ReplicatedStorage/Packages/Cmdr".to_string(), String::new())]);
        assert!(vendored_key(&keys, "ReplicatedStorage/Packages/Cmdr/Shared/Util").is_some());
        assert!(vendored_key(&keys, "ReplicatedStorage/Packages/CmdrExtra").is_none());
    }
}
