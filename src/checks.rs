use crate::gates;
mod invariants;
mod rows;
mod source_set;
pub mod studio;
mod told;
use anyhow::{Context, Result};
use serde_json::Value;
pub use source_set::{check_source_set, SourceCheck, SourceFamily, SourceFinding};
use std::{collections::HashSet, ffi::OsString, path::Path, path::PathBuf};

#[derive(Clone, serde::Serialize)]
pub(crate) struct Finding {
    pub(crate) path: String,
    line: i64,
    col: i64,
    pub(crate) id: String,
    #[serde(skip)]
    disposition: u8,
    subject: String,
    remedy: String,
}
fn disposition(id: &str) -> u8 {
    let id = id.trim_end_matches('!');
    if id == "TYPE10" {
        3
    } else if [
        "BC3", "TYPE3", "WRIT12", "WRIT14", "WRIT15", "WRIT22", "WRIT36", "WRIT37", "WRIT40",
        "WRIT43",
    ]
    .contains(&id)
    {
        1
    } else if [
        "BC1", "BC7", "DATA1", "DATA5", "DATA8", "DATA17", "DATA21", "DATA23", "DATA29", "DATA30",
        "DATA31", "DATA32", "DATA33", "DATA35", "DATA36", "DATA37", "DEBUG2", "DEBUG11", "DES2",
        "GATE1", "GATE2", "GATE3", "GATE4", "GATE5", "GATE6", "GATE7", "OPT8", "OPT12", "OPT15",
        "OPT20", "OPT16", "OPT17", "OPT24", "OPT25", "OUT1", "REV4", "REV10", "TYPE1", "TYPE7",
        "TYPE8", "TYPE9", "BC5", "WRIT1", "WRIT8", "WRIT18", "WRIT19", "WRIT23", "WRIT25",
        "WRIT29", "WRIT30", "WRIT31", "WRIT33", "WRIT34", "WRIT35", "WRIT38", "WRIT39", "WRIT41",
        "WRIT42", "WRIT44", "WRIT45", "WRIT46", "WRIT47", "WRIT48", "WRIT49", "WRIT50", "WRIT51",
        "WRIT58", "WRIT64", "WRIT65", "WRIT66", "WRIT67", "BC8",
    ]
    .contains(&id)
    {
        0
    } else {
        2
    }
}
fn render(
    tool: &str,
    findings: &[Finding],
    show: &dyn Fn(&str) -> String,
    blocked: bool,
) -> String {
    if findings.is_empty() {
        return String::new();
    }
    let mut out = if blocked {
        format!("{tool}: BLOCKED\n\n")
    } else {
        String::new()
    };
    let mut paths = Vec::new();
    for f in findings {
        if !paths.contains(&f.path) {
            paths.push(f.path.clone());
        }
    }
    for path in paths {
        out.push_str(&format!("{}:\n\n", show(&path)));
        let mut rows: Vec<_> = findings.iter().filter(|f| f.path == path).collect();
        rows.sort_by(|a, b| (a.line, a.col, &a.id).cmp(&(b.line, b.col, &b.id)));
        for f in rows {
            out.push_str(&format!(
                "{}|{}|{}|{}|{}\n",
                f.line, f.col, f.id, f.subject, f.remedy
            ));
        }
        out.push('\n');
    }
    out.pop();
    out
}
fn config(tool: &str, now: Option<&str>) -> Result<PathBuf> {
    config_in(&gates::cache(), &gates::harness_root(), tool, now)
}
/// Points the `@harness` alias of the cache's `.luaurc` at the absolute harness `tools` folder,
/// keeping other keys. Generated configs require harness modules through it, so no require has
/// to climb from the cache to the harness, wherever either lives.
fn harness_alias(cache: &Path, harness: &Path) -> Result<()> {
    let tools = harness.join("tools");
    let tools = tools.canonicalize().unwrap_or(tools);
    let rc = cache.join(".luaurc");
    let mut value: Value = std::fs::read_to_string(&rc)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    if !value["aliases"].is_object() {
        value["aliases"] = serde_json::json!({});
    }
    let target = serde_json::json!(tools.to_string_lossy().replace('\\', "/"));
    if value["aliases"]["harness"] != target {
        value["aliases"]["harness"] = target;
        std::fs::write(&rc, format!("{}\n", serde_json::to_string_pretty(&value)?))?;
    }
    Ok(())
}
fn config_in(cache: &Path, harness: &Path, tool: &str, now: Option<&str>) -> Result<PathBuf> {
    std::fs::create_dir_all(cache)?;
    let globals = if cache.join("api_globals.luau").exists() {
        "require(\"./api_globals\")"
    } else {
        "{}"
    };
    let extra = if tool == "style_assess" {
        format!("\t\t\truleconfigs = {{\n\t\t\t\tWRIT29 = {{ options = {{ except = {{ \"GetService\", \"FindFirstChild\", \"FindFirstChildOfClass\", \"FindFirstChildWhichIsA\", \"FindFirstAncestor\", \"FindFirstDescendant\" }} }} }},\n{}\t\t\t}},\n", now.map(|n| format!("\t\t\t\tDES5 = {{ options = {{ now = {} }} }},\n",n)).unwrap_or_default())
    } else if tool == "deny_scan" {
        [
            "BC3", "WRIT18", "DATA29", "OPT11", "WRIT11", "BC1", "OPT12", "BC7", "OPT15", "OPT20",
            "DATA38", "WRIT64", "WRIT65", "BC8", "BC9", "BC10", "BC11",
        ]
        .iter()
        .map(|id| format!("\t\t\t\t{id} = {{ options = deny.{id} }},\n"))
        .collect::<String>()
        .pipe(|s| format!("\t\t\truleconfigs = {{\n{s}\t\t\t}},\n"))
    } else {
        String::new()
    };
    let prefix = if tool == "deny_scan" {
        harness_alias(cache, harness)?;
        "local deny = require(\"@harness/deny_scan/deny_table\")\n".to_string()
    } else {
        String::new()
    };
    let path = cache.join(format!("{tool}.config.luau"));
    std::fs::write(&path, format!("{prefix}return {{\n\tlute = {{\n\t\tlint = {{\n\t\t\tglobals = {globals},\n{extra}\t\t}},\n\t}},\n}}\n"))?;
    Ok(path)
}
trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl<T> Pipe for T {}
pub(crate) fn lint_findings(v: &Value, rules: &Path) -> Result<Vec<Finding>> {
    let known: HashSet<String> = std::fs::read_dir(rules)?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let p = e.path();
            if p.extension()?.to_str()? == "luau" {
                Some(p.file_stem()?.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .collect();
    let mut findings = Vec::new();
    for doc in v["items"].as_array().into_iter().flatten() {
        for item in doc["items"].as_array().into_iter().flatten() {
            let mut id = item["code"].as_str().unwrap_or("void").to_string();
            let msg = item["message"].as_str().unwrap_or("");
            let (subject, remedy) = msg.split_once('|').unwrap_or((msg, ""));
            let mut subject = if subject.is_empty() { "void" } else { subject }.to_string();
            let mut remedy = if remedy.is_empty() { "void" } else { remedy }.to_string();
            if !known.contains(&id) {
                subject = format!(
                    "{id}: {}",
                    if subject == "void" {
                        "source diagnostic"
                    } else {
                        &subject
                    }
                );
                remedy = "fix the source syntax or required checker".into();
                id = "GATE4".into();
            }
            findings.push(Finding {
                path: doc["uri"].as_str().unwrap_or("").into(),
                line: item["range"]["start"]["line"].as_i64().unwrap_or(0) + 1,
                col: item["range"]["start"]["character"].as_i64().unwrap_or(0) + 1,
                // A mixed rule can promote individual findings above its ID's default.
                disposition: if item["severity"] == "error" { 0 } else { disposition(&id) },
                id,
                subject,
                remedy,
            });
        }
    }
    Ok(findings)
}
/// Whether a finding with this rule ID is advisory and leaves the exit status at 0.
pub(crate) fn advisory(id: &str) -> bool {
    disposition(id) == 2
}
pub(crate) fn performance_error(id: &str) -> bool {
    matches!(id, "OPT24" | "OPT25")
}
/// Exit status, stdout and stderr of one family's findings; `show` displays a finding path.
fn report_text(
    tool: &str,
    findings: Vec<Finding>,
    open: bool,
    show: &dyn Fn(&str) -> String,
) -> (i32, String, String) {
    let mut grouped: [Vec<Finding>; 4] = Default::default();
    for f in findings {
        grouped[f.disposition as usize].push(f);
    }
    if tool == "replication_audit" || open {
        let infra: Vec<_> = grouped[..3]
            .iter()
            .flatten()
            .filter(|f| f.id == "GATE4")
            .cloned()
            .collect();
        if !infra.is_empty() {
            return (2, String::new(), render(tool, &infra, show, true));
        }
    }
    if open {
        let (errors, advisory): (Vec<_>, Vec<_>) = grouped[..3]
            .iter()
            .flatten()
            .cloned()
            .partition(|finding| performance_error(&finding.id));
        let stdout = if advisory.is_empty() {
            String::new()
        } else {
            format!("{tool}: NOTED\n\n{}", render(tool, &advisory, show, false))
        };
        if !errors.is_empty() {
            return (2, stdout, render(tool, &errors, show, true));
        }
        return (0, stdout, String::new());
    }
    let stdout = if grouped[2].is_empty() {
        String::new()
    } else {
        format!(
            "{tool}: NOTED\n\n{}",
            render(tool, &grouped[2], show, false)
        )
    };
    let blocking: Vec<_> = grouped[..2].iter().flatten().cloned().collect();
    if !blocking.is_empty() {
        (2, stdout, render(tool, &blocking, show, true))
    } else {
        (0, stdout, String::new())
    }
}
/// `harness check source …` is `harness check studio …`: the rule families run over scripts in
/// an open Studio place.
pub fn run(root: &Path, args: &[OsString]) -> Result<i32> {
    match args.first().and_then(|s| s.to_str()) {
        Some("source") => studio::run(root, &args[1..]),
        Some(other) => anyhow::bail!("unknown check action: {other}"),
        None => anyhow::bail!("missing check action"),
    }
}

/// One repaired text: the new text and the rule IDs that fired, or why the repair failed.
pub type FixResult = std::result::Result<(String, Vec<String>), String>;

/// Runs the style repairs of `fix_pass.luau` over `texts` through a loopback Lute run, so no
/// text reaches a file. Results come back in input order.
pub fn fix_texts(texts: &[String]) -> Result<Vec<FixResult>> {
    let lute = gates::bundled_tool("lute");
    anyhow::ensure!(lute.exists(), "lute-absent: install the harness toolchain");
    let script = gates::harness_root().join("tools/style_assess/fix_pass.luau");
    let run = crate::studio_write::run_lute_loopback(
        &lute,
        &script,
        &serde_json::json!({ "texts": texts }),
        std::time::Duration::from_secs(120),
    )?;
    let posted = match run.posted {
        Some(posted) if run.success => posted,
        _ => anyhow::bail!(
            "style repair failed: {}",
            format!("{}{}", run.stdout, run.stderr)
                .trim()
                .chars()
                .take(300)
                .collect::<String>()
        ),
    };
    let results = posted["results"]
        .as_array()
        .context("style repair returned no results")?;
    anyhow::ensure!(
        results.len() == texts.len(),
        "style repair returned {} results for {} texts",
        results.len(),
        texts.len()
    );
    Ok(results
        .iter()
        .map(|r| match (r["text"].as_str(), r["error"].as_str()) {
            (Some(text), _) => Ok((
                text.to_string(),
                r["changed"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
            )),
            (None, error) => Err(error.unwrap_or("no result").to_string()),
        })
        .collect())
}

const STYLE_USAGE: &str = "usage: harness check style [--fix] --studio-id <id> --path <instance path>... [--now EPOCH]";

/// `harness check style [--fix] --studio-id <id> --path <instance path>...`: with `--fix`,
/// applies the style repairs to the selected Studio scripts in one batch commit guarded by each
/// script's digest; then runs the style family over them.
pub fn run_style(args: &[OsString]) -> Result<i32> {
    let mut args = args.to_vec();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{STYLE_USAGE}");
        return Ok(0);
    }
    let target = crate::studio_write::StudioTarget::take_from(&mut args)?;
    let mut fix = false;
    let mut now = None;
    let mut paths = Vec::new();
    let mut words = args.iter().map(|a| a.to_string_lossy().into_owned());
    while let Some(word) = words.next() {
        match word.as_str() {
            "--fix" => fix = true,
            "--now" => {
                now = Some(
                    words
                        .next()
                        .context("--now needs a value")?
                        .parse::<i64>()?,
                )
            }
            "--path" => {
                let spec = words.next().context("--path needs a value")?;
                paths.push(studio::container_path(&crate::lsp::paths::parse_spec(&spec)?));
            }
            other => anyhow::bail!("unrecognized argument: {other}\n{STYLE_USAGE}"),
        }
    }
    let Some(target) = target else {
        println!("style_assess: REFUSED\n\nstyle checks read Studio scripts; pass --studio-id <id>\n{STYLE_USAGE}");
        return Ok(2);
    };
    anyhow::ensure!(!paths.is_empty(), "name scripts with --path\n{STYLE_USAGE}");
    let mut rpc = match target.connect() {
        Ok(rpc) => rpc,
        Err(e) => {
            println!("style_assess: UNAVAILABLE\n\n{e:#}");
            return Ok(3);
        }
    };
    let mut set = rpc.read_sources(
        &crate::source::Scope::Roots(paths.clone()),
        &mut crate::source::SourceCache::new(),
    )?;
    if fix {
        let selected: Vec<usize> = (0..set.entries.len())
            .filter(|&i| {
                !set.entries[i]
                    .instance_path
                    .starts_with("ReplicatedStorage/Packages/MicroProfiler")
            })
            .collect();
        let texts: Vec<String> = selected
            .iter()
            .map(|&i| set.entries[i].text.to_string())
            .collect();
        let results = match fix_texts(&texts) {
            Ok(results) => results,
            Err(e) => {
                eprintln!("style_assess: BLOCKED\n\n0|0|GATE4|required style repair failed|{e:#}");
                return Ok(3);
            }
        };
        let mut writes = crate::studio_write::StudioWrites::new(&set);
        let mut errors = Vec::new();
        let mut formatted = Vec::new();
        for (&i, result) in selected.iter().zip(results) {
            let entry = &set.entries[i];
            match result {
                Ok((text, ids)) if !ids.is_empty() => {
                    formatted.push(format!("{}: formatted ({})", entry.instance_path, ids.join(", ")));
                    writes.put(&entry.instance_path, text, &entry.class_name)?;
                }
                Ok(_) => {}
                Err(e) => errors.push(format!("{} - {e}", entry.instance_path)),
            }
        }
        let batch = writes.batch()?;
        if !batch.is_empty() {
            crate::studio_write::commit(&mut rpc, &batch)?;
        }
        for line in &formatted {
            println!("{line}");
        }
        if !formatted.is_empty() {
            println!("style_assess: formatted {} scripts", formatted.len());
        }
        if !errors.is_empty() {
            eprintln!(
                "style_assess: BLOCKED\n\n0|0|GATE4|required style repair failed|{}",
                errors.join(" / ").chars().take(300).collect::<String>().replace('|', "/")
            );
            return Ok(3);
        }
        if !batch.is_empty() {
            set = rpc.read_sources(
                &crate::source::Scope::Roots(paths.clone()),
                &mut crate::source::SourceCache::new(),
            )?;
        }
    }
    let families = check_source_set(
        &set,
        &SourceCheck {
            families: vec!["style".into()],
            selected: Some(paths),
            now,
        },
    )?;
    let mut status = 0;
    for family in families {
        print!("{}", family.stdout);
        eprint!("{}", family.stderr);
        if let Some(note) = &family.note {
            println!("{note}");
        }
        status = status.max(family.status);
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The deny_scan config loads under Lute when the harness and the cache share no directory
    /// prefix: its require goes through the absolute `@harness` alias, never a relative climb.
    #[test]
    fn deny_config_loads_with_harness_and_cache_apart() {
        let lute = gates::bundled_tool("lute");
        if !lute.is_file() {
            println!("UNRUN|deny config load requires tools/bin/lute");
            return;
        }
        let harness = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let tools = harness
            .path()
            .join("elsewhere/rblx-harness/tools/deny_scan");
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::copy(
            gates::harness_root().join("tools/deny_scan/deny_table.luau"),
            tools.join("deny_table.luau"),
        )
        .unwrap();
        let cache = home.path().join("nested/home/.cache/harness");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join(".luaurc"), "{\"aliases\": {\"keep\": \"/x\"}}").unwrap();
        let root = harness.path().join("elsewhere/rblx-harness");
        for (label, root) in [
            ("copy", root.as_path()),
            ("checkout", &gates::harness_root()),
        ] {
            let cfg = config_in(&cache, root, "deny_scan", None).unwrap();
            let text = std::fs::read_to_string(&cfg).unwrap();
            assert!(!text.contains("../"), "{label}: {text}");
            let rc: Value =
                serde_json::from_str(&std::fs::read_to_string(cache.join(".luaurc")).unwrap())
                    .unwrap();
            assert_eq!(rc["aliases"]["keep"], "/x");
            assert!(Path::new(rc["aliases"]["harness"].as_str().unwrap()).is_absolute());
            let probe = home.path().join("probe.luau");
            std::fs::write(
                &probe,
                "local luau = require(\"@std/luau\")\nlocal args = { ... }\nlocal lint = luau.loadModule(args[2]).lute.lint\nprint(lint.ruleconfigs.BC7.options.id)\n",
            )
            .unwrap();
            let out = std::process::Command::new(&lute)
                .arg("run")
                .arg(&probe)
                .arg(&cfg)
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim(),
                "BC7",
                "{label}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}
