//! Generated index: the harness entries of a project's TOOLS.md, from command help and the MCP
//! tool list. Also the module-header and typed-public-function checks of `check project`.

use crate::checks::{check_source_set, SourceCheck};
use crate::source::SourceSet;
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{collections::BTreeMap, ffi::OsString, fs, path::Path};

const TOOLS_BEGIN: &str = "<!-- BEGIN rblx-harness tools -->";
const TOOLS_END: &str = "<!-- END rblx-harness tools -->";
const VENDORED: &str = "packages/vendored.json";

/// MCP tool groups in the order an agent meets them; the server instructions use the same order.
const TOOL_GROUPS: &[(&str, &[&str])] = &[
    ("Find code", &["project_inspect", "search_scripts"]),
    ("Read and edit scripts", &["read_script", "edit_script"]),
    ("Create code", &["write_boilerplate"]),
    (
        "Language server",
        &[
            "lsp_diagnostics",
            "lsp_symbols",
            "lsp_navigate",
            "lsp_inspect",
            "lsp_edit",
        ],
    ),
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

/// Differences between the server instructions' group lines and `TOOL_GROUPS`. Each group has
/// one `- Group:` line that names its own tools first, in `TOOL_GROUPS` order; tools of other
/// groups may follow as nearby alternatives. A line that is not a group names no tool.
pub fn instruction_drift() -> Vec<String> {
    let names = mcp_tool_names();
    let mut drift = Vec::new();
    let mut seen = Vec::new();
    for line in crate::mcp::INSTRUCTIONS.split("\n- ").skip(1) {
        let Some((label, body)) = line.split_once(':') else {
            continue;
        };
        let mut named: Vec<&str> = Vec::new();
        for word in body.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            if names.iter().any(|n| n == word) && !named.contains(&word) {
                named.push(word);
            }
        }
        match TOOL_GROUPS.iter().find(|(group, _)| *group == label) {
            Some((group, tools)) => {
                seen.push(*group);
                let lead: Vec<&str> = named.iter().take(tools.len()).copied().collect();
                if lead != *tools {
                    drift.push(format!(
                        "{group}: the instructions name {} first; TOOL_GROUPS has {}",
                        lead.join(", "),
                        tools.join(", ")
                    ));
                }
            }
            None if !named.is_empty() => drift.push(format!(
                "{label}: not a tool group but names {}",
                named.join(", ")
            )),
            None => {}
        }
    }
    for (group, _) in TOOL_GROUPS {
        match seen.iter().filter(|g| *g == group).count() {
            1 => {}
            0 => drift.push(format!("{group}: no line in the server instructions")),
            n => drift.push(format!("{group}: {n} lines in the server instructions")),
        }
    }
    drift
}

/// Names of the tools the MCP server serves, sorted.
pub fn mcp_tool_names() -> Vec<String> {
    crate::mcp::tools().into_iter().map(|(name, _)| name).collect()
}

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
        _ => bail!("usage: harness docs tools [--check]"),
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
        "\n- Paths are project-relative. Long results page.\n- Find shared modules with `lsp_symbols`; `lsp_inspect` hover reads their header comments.\n{TOOLS_END}"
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

/// Whether a script path lies in vendored code: an `_Index` folder or a path in `keys`.
pub(crate) fn is_vendored(keys: &BTreeMap<String, String>, path: &str) -> bool {
    path.split('/').any(|name| name == "_Index") || vendored_key(keys, path).is_some()
}

/// The vendored key covering a module path under a region, if any.
fn vendored_key<'a>(keys: &'a BTreeMap<String, String>, module: &str) -> Option<&'a String> {
    keys.keys()
        .find(|key| module == key.as_str() || module.starts_with(&format!("{key}/")))
}

/// `harness check project` findings from the project's files: a stale TOOLS.md entry only.
pub fn check_tools(root: &Path) -> Vec<String> {
    match tools_drift(root) {
        Ok(true) => vec![
            "index drift: TOOLS.md harness entries are stale; run `harness docs tools`".into(),
        ],
        Ok(false) => vec![],
        Err(e) => vec![format!("index: TOOLS.md: {e:#}")],
    }
}

/// Harness-owned ModuleScripts of a Studio `SourceSet`: those under a top-level package that the
/// harness's `packages/` supplies, outside `_Index` and the vendored list.
pub fn owned_studio_modules(set: &SourceSet, vendored: &BTreeMap<String, String>) -> Vec<String> {
    let packages = crate::gates::harness_root().join("packages");
    set.entries
        .iter()
        .filter(|e| e.class_name == "ModuleScript")
        .map(|e| e.instance_path.clone())
        .filter(|path| {
            let parts: Vec<&str> = path.split('/').collect();
            parts.len() >= 3
                && !parts.contains(&"_Index")
                && vendored_key(vendored, path).is_none()
                && ["", ".luau", ".lua"]
                    .iter()
                    .any(|ext| packages.join(parts[..3].join("/") + ext).exists())
        })
        .collect()
}

/// WRIT66 and WRIT67 findings for the `selected` instance paths of `set`, as `check project`
/// lines. Advisory findings are left out. `show` maps an instance path to the path a line names.
pub fn module_errors(
    set: &SourceSet,
    selected: Vec<String>,
    show: &dyn Fn(&str) -> String,
) -> Vec<String> {
    if selected.is_empty() {
        return Vec::new();
    }
    let check = SourceCheck {
        families: vec!["modules".into()],
        selected: Some(selected),
        now: None,
    };
    let families = match check_source_set(set, &check) {
        Ok(families) => families,
        Err(e) => return vec![format!("modules: {e:#}")],
    };
    let mut errors = Vec::new();
    for family in families {
        if family.findings.is_empty() && family.status != 0 {
            let detail = format!("{}{}", family.stdout, family.stderr);
            errors.push(format!("modules: {}", detail.trim()));
        }
        for f in family.findings {
            if crate::checks::advisory(&f.id) {
                continue;
            }
            let path = show(&f.instance_path);
            errors.push(match f.id.as_str() {
                "WRIT66" => format!("module header is absent: {path} ({})", f.remedy),
                "WRIT67" => {
                    let name = f.subject.rsplit(": ").next().unwrap_or(&f.subject);
                    format!(
                        "public function is untyped: {path}:{} {name} ({})",
                        f.line, f.remedy
                    )
                }
                _ => format!("{}: {path}:{} {} ({})", f.id, f.line, f.subject, f.remedy),
            });
        }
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
    fn vendored_keys_cover_their_folders() {
        let keys = BTreeMap::from([("ReplicatedStorage/Packages/Cmdr".to_string(), String::new())]);
        assert!(vendored_key(&keys, "ReplicatedStorage/Packages/Cmdr/Shared/Util").is_some());
        assert!(vendored_key(&keys, "ReplicatedStorage/Packages/CmdrExtra").is_none());
    }
}
