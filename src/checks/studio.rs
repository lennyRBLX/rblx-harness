//! `harness check studio`: checks scripts in an open Studio place without files. The place's
//! language server reports type errors and Luau lints (its broker syncs the touched scripts
//! first), and the rule families run over a `SourceSet` read into memory. `--changed` reads a
//! `PostToolUse` hook event for `mcp__Roblox_Studio__multi_edit` from stdin, and blocks when a
//! `replace_all` edit's `old_string` is still in the script's stored source or editor draft.
use super::source_set::{check_source_set, SourceCheck};
use crate::source::{Scope, SourceCache, SourceSet};
use crate::studio_write::{escape_segment, StudioTarget};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::{ffi::OsString, io::Read, path::Path};

const REMNANTS_LUAU: &str = include_str!("remnants.luau");
const REMNANT_ROUTE: &str = "Rename identifiers with lsp_edit rename; use multi_edit replace_all only for dot-free text. Re-read the script and finish the edit.";

const USAGE: &str = "usage: harness check studio (--changed | --studio-id <id> --path <instance path>...) [--place <name>] [--only <families>] [--mcp-cmd <cmd>]";

/// The `/`-joined, escaped instance path of a Studio MCP dot path such as
/// `game.ServerScriptService.Main`.
pub fn dot_path(path: &str) -> String {
    let path = path.strip_prefix("game.").unwrap_or(path);
    path.split('.')
        .map(escape_segment)
        .collect::<Vec<_>>()
        .join("/")
}

struct Request {
    target: StudioTarget,
    paths: Vec<String>,
    place: Option<String>,
    families: Vec<String>,
    hook: bool,
    /// Hook runs only: each `replace_all` edit's `old_string` that its `new_string` lacks.
    remnants: Vec<String>,
}

fn parse(mut args: Vec<OsString>) -> Result<Request> {
    let target = StudioTarget::take_from(&mut args)?;
    let words: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let mut paths = Vec::new();
    let mut place = None;
    let mut families = Vec::new();
    let mut changed = false;
    let mut rest = words.iter();
    while let Some(word) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| anyhow!("{name} needs a value\n{USAGE}"))
        };
        match word.as_str() {
            "--changed" => changed = true,
            "--path" => paths.push(value("--path")?),
            "--place" => place = Some(value("--place")?),
            "--only" => {
                families = value("--only")?
                    .split(',')
                    .map(str::to_string)
                    .collect()
            }
            other => bail!("unrecognized argument: {other}\n{USAGE}"),
        }
    }
    if changed {
        let mut input = String::new();
        std::io::stdin()
            .take(4 * 1024 * 1024)
            .read_to_string(&mut input)?;
        let event: Value = serde_json::from_str(&input).context("--changed reads a hook event")?;
        let tool_input = &event["tool_input"];
        let file = tool_input["file_path"]
            .as_str()
            .context("the hook event has no tool_input.file_path")?;
        let studio = tool_input["studio_id"]
            .as_str()
            .context("the hook event has no tool_input.studio_id")?;
        paths.push(dot_path(file));
        let mut remnants: Vec<String> = Vec::new();
        for edit in tool_input["edits"].as_array().into_iter().flatten() {
            let (Some(old), new) = (edit["old_string"].as_str(), edit["new_string"].as_str())
            else {
                continue;
            };
            let replaced = edit["replace_all"] == true && !old.is_empty();
            if replaced && !new.unwrap_or("").contains(old) && !remnants.iter().any(|r| r == old) {
                remnants.push(old.to_string());
            }
        }
        let mcp_cmd = target.and_then(|t| t.mcp_cmd);
        return Ok(Request {
            target: StudioTarget {
                studio_id: studio.to_string(),
                mcp_cmd,
            },
            paths,
            place,
            families,
            hook: true,
            remnants,
        });
    }
    let target = target.ok_or_else(|| anyhow!("--studio-id is required\n{USAGE}"))?;
    anyhow::ensure!(!paths.is_empty(), "name scripts with --path\n{USAGE}");
    Ok(Request {
        target,
        paths,
        place,
        families,
        hook: false,
        remnants: Vec::new(),
    })
}

/// Language-server diagnostics and rule findings for `request`'s scripts.
fn check(root: &Path, request: &Request) -> Result<Value> {
    let mut rpc = request.target.connect()?;
    let identity = rpc.read_place_identity(&request.target.studio_id)?;
    let place_id = identity["place_id"].as_u64().unwrap_or(0);
    let places = crate::studio::read_places_block(&root.join("AGENTS.md")).unwrap_or_default();
    let place = request.place.clone().or_else(|| {
        places
            .iter()
            .find(|(_, id)| **id == place_id)
            .map(|(name, _)| name.clone())
    });
    let lsp = match &place {
        Some(place) => {
            let args = json!({"place": place, "paths": request.paths, "limit": 100});
            crate::lsp::query(root, "diagnostics", args).unwrap_or_else(|e| {
                json!({"status": "unavailable", "error": format!("{e:#}")})
            })
        }
        None => json!({"status": "unavailable",
                       "error": format!("PlaceId {place_id} is not in the AGENTS.md places block")}),
    };
    // The broker reads the place through its digest cache, so an edit costs one digest pass
    // plus the changed scripts. Without a mapped place or a broker, read Studio directly.
    let broker = place.as_ref().map(|place| {
        crate::lsp::rules(root, place, &request.paths, &request.families)
    });
    let report = match broker {
        Some(Ok(report)) => report,
        other => {
            let reason = match other {
                Some(Err(error)) => format!("{error:#}"),
                _ => "unmapped place".to_string(),
            };
            rpc.set_target(&request.target.studio_id);
            rpc.set_datamodel("Edit");
            let set = rpc.read_sources(&Scope::Place, &mut SourceCache::new())?;
            let mut report = rule_report(root, &set, &request.paths, &request.families)?;
            report["source"] = json!({"read": "studio", "reason": reason});
            report
        }
    };
    let mut status = report["status"].as_i64().unwrap_or(0) as i32;
    let rules = report["rules"].clone();
    let present: Vec<String> = report["present"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect();
    let errors = lsp["errors"].as_u64().unwrap_or(0);
    if errors > 0 {
        status = status.max(2);
    }
    let missing: Vec<&String> = request
        .paths
        .iter()
        .filter(|p| !present.contains(p))
        .collect();
    Ok(json!({
        "place": place,
        "place_id": place_id,
        "paths": request.paths,
        "missing": missing,
        "status": if status == 0 { "clear" } else if status == 3 { "unavailable" } else { "blocked" },
        "lsp": lsp,
        "rules": rules,
        "source": report.get("source").cloned().unwrap_or(json!({"read": "broker"})),
    }))
}

/// One line per `replace_all` needle still in the hook's script, counting its stored source and
/// editor draft. Only counts leave Studio.
fn remnants(request: &Request) -> Result<Vec<String>> {
    let path = &request.paths[0];
    let mut rpc = request.target.connect()?;
    let code = crate::studio_link::luau_request(
        REMNANTS_LUAU,
        &json!({"path": path, "needles": request.remnants}),
    );
    let raw = rpc.call(
        "execute_luau",
        json!({"code": code, "datamodel_type": "Edit"}),
        Some(&request.target.studio_id),
    )?;
    let reply = crate::studio_link::decode_reply(&raw)?;
    if let Some(cause) = reply["missing"].as_str() {
        bail!("{path} is {cause}");
    }
    let mut lines = Vec::new();
    for (needle, row) in request
        .remnants
        .iter()
        .zip(reply["counts"].as_array().into_iter().flatten())
    {
        let stored = row["stored"].as_u64().unwrap_or(0);
        let editor = row["editor"].as_u64();
        if stored > 0 || editor.unwrap_or(0) > 0 {
            let editor = editor.map_or("an unreadable".to_string(), |n| n.to_string());
            lines.push(format!(
                "{path}: `{needle}` left {stored} in stored source, {editor} in editor draft"
            ));
        }
    }
    Ok(lines)
}

/// Rule findings for `paths` over `set`: `{present, status, rules}`. `modules` runs only on
/// touched harness-owned modules. Shared by direct reads and the language-server broker.
pub fn rule_report(
    project: &Path,
    set: &SourceSet,
    paths: &[String],
    families: &[String],
) -> Result<Value> {
    let mut families = if families.is_empty() {
        vec!["correctness".into(), "replication".into(), "style".into()]
    } else {
        families.to_vec()
    };
    let owned = crate::docs::owned_studio_modules(
        set,
        &crate::docs::vendored(project).unwrap_or_default(),
    );
    let touched_owned: Vec<String> = paths
        .iter()
        .filter(|p| owned.contains(p))
        .cloned()
        .collect();
    let mut rules = Vec::new();
    let mut status = 0;
    let present: Vec<String> = paths
        .iter()
        .filter(|p| set.get(p).is_some())
        .cloned()
        .collect();
    if !present.is_empty() {
        families.retain(|f| f != "modules");
        let found = check_source_set(
            set,
            &SourceCheck {
                families,
                selected: Some(present.clone()),
                now: None,
            },
        )?;
        let modules = if touched_owned.is_empty() {
            Vec::new()
        } else {
            check_source_set(
                set,
                &SourceCheck {
                    families: vec!["modules".into()],
                    selected: Some(touched_owned),
                    now: None,
                },
            )?
        };
        for family in found.into_iter().chain(modules) {
            status = status.max(family.status);
            rules.push(json!({
                "family": family.name,
                "status": family.status,
                "findings": family.findings,
                "report": format!("{}{}", family.stdout, family.stderr).trim(),
            }));
        }
    }
    Ok(json!({"present": present, "status": status, "rules": rules}))
}

/// One line per finding, for the hook's message to the agent.
fn summary(report: &Value) -> String {
    let mut lines = Vec::new();
    for item in report["lsp"]["items"].as_array().into_iter().flatten() {
        lines.push(format!(
            "{}:{}:{} {} {}",
            item["path"].as_str().unwrap_or(""),
            item["line"],
            item["column"],
            item["severity"].as_str().unwrap_or(""),
            item["message"].as_str().unwrap_or("")
        ));
    }
    if let Some(error) = report["lsp"]["error"].as_str() {
        lines.push(format!("lsp unavailable: {error}"));
    }
    for family in report["rules"].as_array().into_iter().flatten() {
        for f in family["findings"].as_array().into_iter().flatten() {
            lines.push(format!(
                "{}:{}:{} {} {} | {}",
                f["instance_path"].as_str().unwrap_or(""),
                f["line"],
                f["col"],
                f["id"].as_str().unwrap_or(""),
                f["subject"].as_str().unwrap_or(""),
                f["remedy"].as_str().unwrap_or("")
            ));
        }
        if family["findings"].as_array().is_none_or(Vec::is_empty) && family["status"] != 0 {
            lines.push(format!("{}: {}", family["family"], family["report"]));
        }
    }
    lines.truncate(60);
    lines.join("\n")
}

/// `harness check studio …`. A hook run always exits 0 and answers in hook JSON.
pub fn run(root: &Path, args: &[OsString]) -> Result<i32> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(0);
    }
    let request = parse(args.to_vec())?;
    // The remnant check runs first and alone, so a failed rule check cannot hide it.
    let left = (request.hook && !request.remnants.is_empty()).then(|| remnants(&request));
    let result = check(root, &request);
    if request.hook {
        let mut parts = Vec::new();
        let mut blocked = false;
        match left {
            Some(Ok(lines)) if !lines.is_empty() => {
                blocked = true;
                parts.push(format!(
                    "multi_edit replace_all left matches behind:\n{}\n{REMNANT_ROUTE}",
                    lines.join("\n")
                ));
            }
            Some(Err(error)) => parts.push(format!("replace_all check unavailable: {error:#}")),
            _ => {}
        }
        match &result {
            Ok(report) if report["status"] == "clear" && report["lsp"]["total"] == 0 => {}
            Ok(report) => {
                blocked |= report["status"] == "blocked";
                parts.push(format!(
                    "harness check studio {} ({}):\n{}",
                    report["paths"][0].as_str().unwrap_or(""),
                    report["status"].as_str().unwrap_or(""),
                    summary(report)
                ));
            }
            Err(error) => parts.push(format!("harness check studio unavailable: {error:#}")),
        }
        if parts.is_empty() {
            println!("{{}}");
            return Ok(0);
        }
        let message = parts.join("\n\n");
        let mut out = json!({"hookSpecificOutput": {
            "hookEventName": "PostToolUse",
            "additionalContext": message,
        }});
        if blocked {
            out["decision"] = json!("block");
            out["reason"] = json!(message);
        }
        println!("{out}");
        return Ok(0);
    }
    let report = result?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(match report["status"].as_str() {
        Some("clear") => 0,
        Some("unavailable") => 3,
        _ => 2,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dot_paths_become_escaped_instance_paths() {
        assert_eq!(
            dot_path("game.ServerScriptService.Services.Main"),
            "ServerScriptService/Services/Main"
        );
        assert_eq!(dot_path("StarterGui.A/B"), "StarterGui/A%2FB");
    }
}
