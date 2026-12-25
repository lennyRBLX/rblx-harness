//! `harness check studio`: checks scripts in an open Studio place without files. The place's
//! language server reports type errors and Luau lints (its broker syncs the touched scripts
//! first), and the rule families run over a `SourceSet` read into memory. With a session
//! baseline held in the broker, each finding is marked new or old, and only new errors block.
//! A named script that is not found reports `missing`, and a language server that cannot answer
//! reports `unrun`; both exit 2. The report prints as text rows, or whole with `--json`.
//! `--changed` reads a `PostToolUse` hook event for `mcp__Roblox_Studio__multi_edit` from
//! stdin, and blocks when a `replace_all` edit's `old_string` is still in the script's stored
//! source or editor draft; it tells one session each notice and advisory once.
use super::{
    invariants,
    rows::{self, Row},
    source_set::{check_source_set, SourceCheck, DEFAULT_FAMILIES},
    told::Told,
};
use crate::lsp::paths::{self, PathSpec};
use crate::source::{Scope, SourceCache, SourceSet};
use crate::studio_write::{escape_segment, StudioTarget};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

const REMNANTS_LUAU: &str = include_str!("remnants.luau");
const SYNC_LUAU: &str = include_str!("../lsp/sync.luau");
const REMNANT_ROUTE: &str = "Rename identifiers with lsp_edit rename; use multi_edit replace_all only for dot-free text. Re-read the script and finish the edit.";
/// Finding rows in the hook's message. With its header and closing line the message stays
/// within 40 lines and 6,000 characters.
const ROW_LINES: usize = 38;
const ROW_CHARS: usize = 5700;
const STOPPED_NOTE: &str =
    "Later edits in this session go unchecked, without this notice again, until the check can run.";

const USAGE: &str = "usage: harness check studio (--changed | --studio-id <id> (--path <instance path>... | --invariants <json|file|->)) [--place <name>] [--only <families>] [--summary] [--json [--new-only]] [--mcp-cmd <cmd>]";

/// The `/`-joined, escaped instance path of a Studio MCP dot path such as
/// `game.ServerScriptService.Main`, split at every dot.
pub fn dot_path(path: &str) -> String {
    let path = path.strip_prefix("game.").unwrap_or(path);
    path.split('.')
        .map(escape_segment)
        .collect::<Vec<_>>()
        .join("/")
}

struct Request {
    target: StudioTarget,
    /// Instance paths as given: JSON arrays, `/` paths or dot paths.
    paths: Vec<String>,
    place: Option<String>,
    families: Vec<String>,
    hook: bool,
    /// Hook runs only: each `replace_all` edit's `old_string` that its `new_string` lacks.
    remnants: Vec<String>,
    /// Hook runs only: the event's session id, which keys what the hook has told.
    session: Option<String>,
    /// Hook runs only: try a stopped check again and answer nothing.
    recheck: bool,
    /// Broker baseline keys to compare with, first held one wins.
    baseline_keys: Vec<String>,
    json: bool,
    new_only: bool,
    summary: bool,
    invariants: Option<Value>,
}

fn baseline_keys(session: Option<&str>) -> Vec<String> {
    let mut keys: Vec<String> = session
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .into_iter()
        .collect();
    let own = crate::lsp::session_key();
    if !keys.contains(&own) {
        keys.push(own);
    }
    keys
}

/// The request a `PostToolUse` multi_edit event describes.
fn changed_request(
    event: &Value,
    place: Option<String>,
    families: Vec<String>,
    mcp_cmd: Option<String>,
) -> Result<Request> {
    let tool_input = &event["tool_input"];
    let file = tool_input["file_path"]
        .as_str()
        .context("the hook event has no tool_input.file_path")?;
    let studio = tool_input["studio_id"]
        .as_str()
        .context("the hook event has no tool_input.studio_id")?;
    let mut remnants: Vec<String> = Vec::new();
    for edit in tool_input["edits"].as_array().into_iter().flatten() {
        let (Some(old), new) = (edit["old_string"].as_str(), edit["new_string"].as_str()) else {
            continue;
        };
        let replaced = edit["replace_all"] == true && !old.is_empty();
        if replaced && !new.unwrap_or("").contains(old) && !remnants.iter().any(|r| r == old) {
            remnants.push(old.to_string());
        }
    }
    Ok(Request {
        target: StudioTarget {
            studio_id: studio.to_string(),
            mcp_cmd,
        },
        paths: vec![file.to_string()],
        place,
        families,
        hook: true,
        remnants,
        session: event["session_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        recheck: false,
        baseline_keys: baseline_keys(event["session_id"].as_str()),
        json: false,
        new_only: false,
        summary: false,
        invariants: None,
    })
}

pub(super) fn read_stdin() -> Result<String> {
    let mut input = String::new();
    std::io::stdin()
        .take(4 * 1024 * 1024)
        .read_to_string(&mut input)?;
    Ok(input)
}

fn parse(root: &Path, mut args: Vec<OsString>) -> Result<Request> {
    let target = StudioTarget::take_from(&mut args)?;
    let words: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let mut paths = Vec::new();
    let mut place = None;
    let mut families = Vec::new();
    let mut changed = false;
    let mut recheck = false;
    let mut json = false;
    let mut new_only = false;
    let mut summary = false;
    let mut invariants = None;
    let mut rest = words.iter();
    while let Some(word) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| anyhow!("{name} needs a value\n{USAGE}"))
        };
        match word.as_str() {
            "--changed" => changed = true,
            "--recheck" => recheck = true,
            "--json" => json = true,
            "--new-only" => new_only = true,
            "--summary" => summary = true,
            "--path" => paths.push(value("--path")?),
            "--place" => place = Some(value("--place")?),
            "--invariants" => invariants = Some(value("--invariants")?),
            "--only" => families = value("--only")?.split(',').map(str::to_string).collect(),
            other => bail!("unrecognized argument: {other}\n{USAGE}"),
        }
    }
    if changed {
        let event: Value =
            serde_json::from_str(&read_stdin()?).context("--changed reads a hook event")?;
        let mut request = changed_request(&event, place, families, target.and_then(|t| t.mcp_cmd))?;
        request.recheck = recheck;
        return Ok(request);
    }
    let target = target.ok_or_else(|| anyhow!("--studio-id is required\n{USAGE}"))?;
    let invariants = invariants
        .map(|source| invariants::spec(root, &source))
        .transpose()?;
    anyhow::ensure!(
        invariants.is_some() || !paths.is_empty(),
        "name scripts with --path\n{USAGE}"
    );
    Ok(Request {
        target,
        paths,
        place,
        families,
        hook: false,
        remnants: Vec::new(),
        session: None,
        recheck: false,
        baseline_keys: baseline_keys(None),
        json,
        new_only: new_only && json,
        summary,
        invariants,
    })
}

fn under(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The escaped path of a spec read as a container: a dot path splits at every dot.
pub(super) fn container_path(spec: &PathSpec) -> String {
    let names = paths::spec_names(spec);
    names.iter().map(|name| escape_segment(name)).collect::<Vec<_>>().join("/")
}

/// Resolves instance-path specs against `set`: the found paths in order, a container's scripts
/// for the container, and one `{spec, reason}` per spec that names neither. `strict` refuses a
/// dot path whose match has dotted names; hook events, which come from the Studio MCP and name
/// one script, resolve them and take no container.
pub fn resolve_specs(
    set: &SourceSet,
    specs: &[String],
    backups: &[String],
    strict: bool,
) -> (Vec<String>, Vec<Value>) {
    let known: Vec<&str> = set
        .entries
        .iter()
        .map(|e| e.instance_path.as_str())
        .collect();
    let mut found: Vec<String> = Vec::new();
    let mut missing = Vec::new();
    for spec in specs {
        let parsed = paths::parse_spec(spec);
        let result = parsed
            .as_ref()
            .map_err(|e| anyhow!("{e:#}"))
            .and_then(|s| paths::resolve_with(s, known.iter().copied(), strict));
        match result {
            Ok(path) if set.get(&path).is_some() => {
                if !found.contains(&path) {
                    found.push(path);
                }
            }
            Ok(path) => missing.push(json!({"spec": spec,
                "reason": format!("ambiguous: several sibling scripts share {path}")})),
            Err(error) => {
                // A container stands for the scripts under it.
                let container = parsed.as_ref().map(container_path).unwrap_or_default();
                let inside: Vec<&str> =
                    known.iter().copied().filter(|path| under(path, &container)).collect();
                if strict && !inside.is_empty() {
                    for path in inside {
                        if !found.iter().any(|f| f == path) {
                            found.push(path.to_string());
                        }
                    }
                    continue;
                }
                let backup = match &parsed {
                    Ok(PathSpec::Exact(path)) => backups.iter().find(|b| under(path, b)),
                    _ => None,
                };
                let reason = match backup {
                    Some(root) => format!(
                        "backup: {spec} is inside the HarnessBackup subtree {root}, which checks skip"
                    ),
                    None => format!("{error:#}"),
                };
                missing.push(json!({"spec": spec, "reason": reason}));
            }
        }
    }
    (found, missing)
}

/// `HarnessBackup` subtree roots in the target Studio, for direct reads.
fn backup_roots(rpc: &mut crate::studio_link::StudioRpc) -> Result<Vec<String>> {
    let code = crate::studio_link::luau_request(SYNC_LUAU, &json!({"op": "backups"}));
    let raw = rpc.call(
        "execute_luau",
        json!({"code": code, "datamodel_type": "Edit"}),
        None,
    )?;
    let reply = crate::studio_link::decode_reply(&raw)?;
    Ok(reply["backups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect())
}

/// Marks each rule finding in `report` `new` unless the same rule fired on the same normalized
/// line text of the same script in `old` (its report and source set). Returns the baseline
/// counts: old errors and old findings.
pub fn mark_findings(
    report: &mut Value,
    set: &SourceSet,
    old: Option<(&Value, &SourceSet)>,
) -> Value {
    fn key(set: &SourceSet, finding: &Value) -> (String, String, String) {
        let path = finding["instance_path"].as_str().unwrap_or("");
        let line = finding["line"].as_i64().unwrap_or(1).max(1) as usize - 1;
        let text = set
            .get(path)
            .map(|e| paths::normalized_line(&e.text, line))
            .unwrap_or_default();
        (
            path.to_string(),
            finding["id"].as_str().unwrap_or("").to_string(),
            text,
        )
    }
    let mut counts: HashMap<(String, String, String), usize> = HashMap::new();
    if let Some((old_report, old_set)) = old {
        for family in old_report["rules"].as_array().into_iter().flatten() {
            for finding in family["findings"].as_array().into_iter().flatten() {
                *counts.entry(key(old_set, finding)).or_insert(0) += 1;
            }
        }
    }
    let (mut errors, mut findings) = (0, 0);
    for family in report["rules"].as_array_mut().into_iter().flatten() {
        for finding in family["findings"].as_array_mut().into_iter().flatten() {
            let new = match counts.get_mut(&key(set, finding)) {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    false
                }
                _ => true,
            };
            finding["new"] = json!(new);
            if !new {
                findings += 1;
                errors += usize::from(finding["error"] == true);
            }
        }
    }
    match old {
        Some(_) => json!({"status": "held", "errors": errors, "findings": findings}),
        None => json!({"status": "none"}),
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// Per-script counts of language-server diagnostics and rule findings.
fn script_counts(report: &Value) -> Vec<Value> {
    let mut rows: BTreeMap<String, [u64; 5]> = BTreeMap::new();
    for item in report["lsp"]["items"].as_array().into_iter().flatten() {
        let row = rows
            .entry(item["path"].as_str().unwrap_or("").to_string())
            .or_default();
        match item["severity"].as_str() {
            Some("error") => row[0] += 1,
            Some("warning") => row[1] += 1,
            _ => {}
        }
        row[4] += u64::from(item["new"] != false);
    }
    for family in report["rules"].as_array().into_iter().flatten() {
        for f in family["findings"].as_array().into_iter().flatten() {
            let row = rows
                .entry(f["instance_path"].as_str().unwrap_or("").to_string())
                .or_default();
            if f["error"] == true {
                row[2] += 1;
            } else {
                row[3] += 1;
            }
            row[4] += u64::from(f["new"] != false);
        }
    }
    rows.into_iter()
        .map(|(path, c)| {
            json!({"path": path, "lsp_errors": c[0], "lsp_warnings": c[1],
                   "rule_errors": c[2], "rule_advisories": c[3], "new": c[4]})
        })
        .collect()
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
    // The broker reads the place through its digest cache, so an edit costs one digest pass
    // plus the changed scripts. Without a mapped place or a broker, read Studio directly.
    let broker = place.as_ref().map(|place| {
        crate::lsp::rules(
            root,
            json!({"place": place, "paths": request.paths, "families": request.families,
                   "baseline_keys": request.baseline_keys, "loose_dots": request.hook}),
        )
    });
    let mut report = match broker {
        Some(Ok(report)) => report,
        other => {
            let reason = match other {
                Some(Err(error)) => format!("{error:#}"),
                _ => "unmapped place".to_string(),
            };
            rpc.set_target(&request.target.studio_id);
            rpc.set_datamodel("Edit");
            let set = rpc.read_sources(&Scope::Place, &mut SourceCache::new())?;
            let backups = backup_roots(&mut rpc).unwrap_or_default();
            let mut set = set;
            set.entries
                .retain(|e| !backups.iter().any(|b| under(&e.instance_path, b)));
            let (found, missing) = resolve_specs(&set, &request.paths, &backups, !request.hook);
            let mut report = rule_report(root, &set, &found, &request.families)?;
            report["baseline"] = mark_findings(&mut report, &set, None);
            report["resolved"] = json!(found);
            report["missing"] = json!(missing);
            report["source"] = json!({"read": "studio", "reason": reason});
            report
        }
    };
    let resolved = strings(&report["resolved"]);
    let missing = report["missing"].as_array().cloned().unwrap_or_default();
    let lsp = match &place {
        _ if resolved.is_empty() => {
            json!({"status": "skipped", "error": "no named script was found"})
        }
        Some(place) => {
            let args = json!({"place": place, "paths": resolved,
                              "limit": if request.json && !request.summary { 100 } else { 500 },
                              "baseline_keys": request.baseline_keys,
                              "new_only": request.new_only});
            crate::lsp::query(root, "diagnostics", args)
                .unwrap_or_else(|e| json!({"status": "unavailable", "error": format!("{e:#}")}))
        }
        None => json!({"status": "unavailable",
                       "error": format!("PlaceId {place_id} is not in the AGENTS.md places block")}),
    };
    let answered = lsp["errors"].is_u64();
    let lsp_new_errors = lsp["new_errors"]
        .as_u64()
        .unwrap_or_else(|| lsp["errors"].as_u64().unwrap_or(0));
    let mut rule_new_errors = 0;
    let mut failed = false;
    let mut unavailable = false;
    for family in report["rules"].as_array().into_iter().flatten() {
        let findings = family["findings"].as_array().cloned().unwrap_or_default();
        rule_new_errors += findings
            .iter()
            .filter(|f| f["error"] == true && f["new"] != false)
            .count() as u64;
        match family["status"].as_i64() {
            Some(3) => unavailable = true,
            // A checker that failed without findings blocks; findings are judged one by one.
            Some(2) if findings.is_empty() => failed = true,
            _ => {}
        }
    }
    let blocked = failed || lsp_new_errors + rule_new_errors > 0;
    if request.new_only {
        for family in report["rules"].as_array_mut().into_iter().flatten() {
            if let Some(findings) = family["findings"].as_array_mut() {
                findings.retain(|f| f["new"] != false);
            }
        }
    }
    let status = if !missing.is_empty() {
        "missing"
    } else if !answered {
        "unrun"
    } else if unavailable {
        "unavailable"
    } else if blocked {
        "blocked"
    } else {
        "clear"
    };
    let rules_baseline = &report["baseline"];
    let lsp_baseline = &lsp["baseline"];
    let held = rules_baseline["status"] == "held" || lsp_baseline["status"] == "held";
    let count = |key: &str| {
        rules_baseline[key].as_u64().unwrap_or(0) + lsp_baseline[key].as_u64().unwrap_or(0)
    };
    let mut out = json!({
        "place": place,
        "place_id": place_id,
        "paths": resolved,
        "missing": missing,
        "status": status,
        "blocked": blocked,
        "baseline": if held {
            json!({"status": "held", "errors": count("errors"), "findings": count("findings")})
        } else {
            json!({"status": "none"})
        },
        "lsp": lsp,
        "rules": report["rules"].clone(),
        "source": report.get("source").cloned().unwrap_or(json!({"read": "broker"})),
    });
    if let Some(stale) = report
        .get("stale")
        .or_else(|| out["lsp"].get("stale"))
        .cloned()
    {
        out["stale"] = stale;
    }
    if request.hook {
        out["lines"] = report["lines"].clone();
    }
    if request.summary && request.json {
        out["scripts"] = json!(script_counts(&out));
        if let Some(items) = out["lsp"].as_object_mut() {
            items.remove("items");
        }
        for family in out["rules"].as_array_mut().into_iter().flatten() {
            if let Some(family) = family.as_object_mut() {
                family.remove("findings");
                family.remove("report");
            }
        }
    }
    Ok(out)
}

fn target_args(target: &StudioTarget) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("--studio-id"),
        target.studio_id.clone().into(),
    ];
    if let Some(cmd) = &target.mcp_cmd {
        args.extend([OsString::from("--mcp-cmd"), cmd.into()]);
    }
    args
}

/// The `check studio` report for scripts a harness command just wrote, plus one line per
/// finding under `summary`. Commands that write scripts outside `multi_edit` call this so their
/// edits get the hook's checks.
pub fn check_written(root: &Path, target: &StudioTarget, paths: &[String]) -> Result<Value> {
    let mut args = target_args(target);
    for path in paths {
        args.extend([OsString::from("--path"), path.into()]);
    }
    let mut report = check(root, &parse(root, args)?)?;
    let rows = rows::lsp_row(&report)
        .into_iter()
        .chain(rows::rows(&report))
        .collect();
    let (summary, _) = summary(&report, rows);
    report["summary"] = json!(summary.lines().collect::<Vec<_>>());
    Ok(report)
}

/// One line per `replace_all` needle still in the hook's script, counting its stored source and
/// editor draft. Only counts leave Studio.
fn remnants(request: &Request, path: &str) -> Result<Vec<String>> {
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

/// Rule findings for `paths` over `set`: `{present, status, rules, lines}`. Each finding carries
/// `error` when its rule blocks. `lines` maps each path to a digest per line, whitespace
/// collapsed, by which the hook knows a line again. `modules` runs only on touched harness-owned
/// modules. Shared by direct reads and the language-server broker.
pub fn rule_report(
    project: &Path,
    set: &SourceSet,
    paths: &[String],
    families: &[String],
) -> Result<Value> {
    let mut families = if families.is_empty() {
        DEFAULT_FAMILIES.map(String::from).to_vec()
    } else {
        families.to_vec()
    };
    let owned =
        crate::docs::owned_studio_modules(set, &crate::docs::vendored(project).unwrap_or_default());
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
            let mut row = json!({
                "family": family.name,
                "status": family.status,
                "findings": family.findings,
                "report": format!("{}{}", family.stdout, family.stderr).trim(),
            });
            if let Some(note) = family.note {
                row["note"] = json!(note);
            }
            rules.push(row);
        }
    }
    let lines: serde_json::Map<String, Value> = present
        .iter()
        .filter_map(|path| Some((path.clone(), line_digests(&set.get(path)?.text))))
        .collect();
    Ok(json!({"present": present, "status": status, "rules": rules, "lines": lines}))
}

fn line_digests(text: &str) -> Value {
    text.split('\n')
        .map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            json!(crate::source_digest::digest(words.join(" ").as_bytes()))
        })
        .collect()
}

/// The text of `rows` within `ROW_LINES` lines and `ROW_CHARS` characters, old findings as a
/// count, and the `once` keys of the rows it shows.
fn summary(report: &Value, mut rows: Vec<Row>) -> (String, Vec<String>) {
    let old = report["baseline"]["findings"].as_u64().unwrap_or(0);
    if old > 0 {
        rows.push(Row {
            text: format!(
                "{old} pre-existing findings not shown ({} errors)",
                report["baseline"]["errors"].as_u64().unwrap_or(0)
            ),
            once: None,
            finding: false,
        });
    }
    let mut out = String::new();
    let mut shown = Vec::new();
    let mut lines = 0;
    let total = rows.len();
    for (index, row) in rows.into_iter().enumerate() {
        lines += row.text.lines().count();
        if lines > ROW_LINES || out.len() + row.text.len() + 1 > ROW_CHARS {
            out.push_str(&format!(
                "\n{} more rows; run `harness check studio --studio-id <id> --path <path>` for all",
                total - index
            ));
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&row.text);
        shown.extend(row.once);
    }
    (out, shown)
}

/// The `--changed` check as a library call. `event` is a `PostToolUse` hook event whose
/// `tool_input` holds `file_path` (any instance-path form; Studio MCP dot paths resolve when
/// one script matches), `studio_id` and optional `edits`, plus an optional `session_id`.
/// Returns the hook answer: `{}` when the run is clear or has nothing this session has not been
/// told, else `hookSpecificOutput`, with `decision: "block"` when a new error or a `replace_all`
/// remnant remains.
pub fn check_changed(
    root: &Path,
    event: &Value,
    families: &[String],
    mcp_cmd: Option<String>,
) -> Value {
    match changed_request(event, None, families.to_vec(), mcp_cmd) {
        Ok(request) => hook_answer(root, &request),
        Err(error) => json!({"hookSpecificOutput": {
            "hookEventName": "PostToolUse",
            "additionalContext": format!("harness check studio unavailable: {error:#}"),
        }}),
    }
}

/// Why no part of the check could judge the script, when none could.
fn cannot_run(result: &Result<Value>) -> Option<String> {
    let report = match result {
        Ok(report) => report,
        Err(error) => return Some(format!("{error:#}")),
    };
    let families = report["rules"].as_array().into_iter().flatten();
    let ran = report["lsp"]["errors"].is_u64()
        || report["missing"][0].is_object()
        || families.into_iter().any(|family| family["status"] != 3);
    let reasons = || {
        rows::lsp_row(report)
            .into_iter()
            .chain(rows::rows(report))
            .map(|row| row.text)
            .collect::<Vec<_>>()
    };
    (!ran).then(|| reasons().join("\n"))
}

/// What the event's session has been told. None without a session id or a writable cache, and
/// then the hook repeats itself.
fn told(root: &Path, request: &Request) -> Option<Told> {
    let session = request.session.as_deref()?;
    Told::open(&dirs::home_dir()?, root, session).ok()
}

/// Tries a stopped check again in its own process, so the edit does not wait for it.
fn start_recheck(root: &Path, request: &Request) -> Result<()> {
    let event = json!({"session_id": request.session, "tool_input":
        {"file_path": request.paths[0], "studio_id": request.target.studio_id}});
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("--root")
        .arg(root)
        .args(["check", "studio", "--changed", "--recheck"])
        .args(target_args(&request.target))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(place) = &request.place {
        command.args(["--place", place]);
    }
    if !request.families.is_empty() {
        command.args(["--only", &request.families.join(",")]);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own group: the agent host may end the hook's group with the hook.
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    let mut stdin = child.stdin.take().context("the recheck has no stdin")?;
    stdin.write_all(event.to_string().as_bytes())?;
    Ok(())
}

fn hook_answer(root: &Path, request: &Request) -> Value {
    let mut told = told(root, request);
    let stopped = told.as_ref().is_some_and(Told::stopped);
    if stopped && told.as_mut().is_some_and(Told::recheck_due) {
        let _ = start_recheck(root, request);
    }
    let result = (!stopped).then(|| check(root, request));
    let cause = result.as_ref().and_then(cannot_run);
    // The remnant check runs on its own, so a failed rule check cannot hide it. It reads the
    // script the check resolved, else the event's path split at every dot.
    let target = match &result {
        Some(Ok(report)) if report["paths"][0].is_string() => {
            report["paths"][0].as_str().unwrap_or_default().to_string()
        }
        _ => match paths::parse_spec(&request.paths[0]) {
            Ok(PathSpec::Exact(path)) => path,
            _ => dot_path(&request.paths[0]),
        },
    };
    let left = (!request.remnants.is_empty()).then(|| remnants(request, &target));
    let mut parts = Vec::new();
    let mut blocked = false;
    let fresh = |key: &str| told.as_ref().is_none_or(|told| !told.knows(key));
    let mut once: Vec<String> = Vec::new();
    let agents = root.join("AGENTS.md");
    if !crate::studio::has_places_block(&agents) {
        let line = format!(
            "{} has no `## places` block, so this edit's place is unknown. Run harness from \
the project root or pass --root; map places with `harness studio map <Name>`.",
            agents.display()
        );
        if fresh(&line) {
            blocked = true;
            parts.push(line.clone());
            once.push(line);
        }
    }
    match left {
        Some(Ok(lines)) if !lines.is_empty() => {
            blocked = true;
            parts.push(format!(
                "multi_edit replace_all left matches behind:\n{}\n{REMNANT_ROUTE}",
                lines.join("\n")
            ));
        }
        Some(Err(error)) => {
            let line = format!("replace_all check unavailable: {error:#}");
            if fresh(&line) {
                parts.push(line.clone());
                once.push(line);
            }
        }
        _ => {}
    }
    match (&cause, &result) {
        (Some(cause), _) => {
            let line = format!("harness check studio unavailable: {cause}");
            if fresh(&line) {
                parts.push(match told {
                    Some(_) => format!("{line}\n{STOPPED_NOTE}"),
                    None => line.clone(),
                });
                once.push(line);
            }
        }
        (None, Some(Ok(report))) if report["status"] != "clear" => {
            let rows: Vec<Row> = rows::lsp_row(report)
                .into_iter()
                .chain(rows::rows(report))
                .filter(|row| row.once.as_deref().is_none_or(&fresh))
                .collect();
            if report["blocked"] == true || !rows.is_empty() {
                let (text, shown) = summary(report, rows);
                blocked |= report["blocked"] == true;
                parts.push(format!(
                    "harness check studio {} ({}):\n{text}",
                    request.paths[0],
                    report["status"].as_str().unwrap_or("")
                ));
                once.extend(shown);
            }
        }
        _ => {}
    }
    if let Some(told) = &mut told {
        // Without the write the next edit repeats a row; it hides none.
        let _ = told.tell(&once);
        if cause.is_some() {
            let _ = told.set_stopped(true);
        }
    }
    if parts.is_empty() {
        return json!({});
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
    out
}

/// Lets the session's later edits be checked again when the check can run.
fn recheck(root: &Path, request: &Request) -> Result<()> {
    if cannot_run(&check(root, request)).is_none() {
        if let Some(mut told) = told(root, request) {
            told.set_stopped(false)?;
        }
    }
    Ok(())
}

/// `harness check studio …`. A hook run always exits 0 and answers in hook JSON.
pub fn run(root: &Path, args: &[OsString]) -> Result<i32> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(0);
    }
    let request = parse(root, args.to_vec())?;
    if request.recheck {
        recheck(root, &request)?;
        return Ok(0);
    }
    if request.hook {
        println!("{}", hook_answer(root, &request));
        return Ok(0);
    }
    if let Some(spec) = &request.invariants {
        let report = invariants::check(&request.target, spec)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(if report["status"] == "pass" { 0 } else { 2 });
    }
    let report = check(root, &request)?;
    if request.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("{}", rows::print(&report, request.summary));
    }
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
