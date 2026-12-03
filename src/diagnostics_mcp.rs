use crate::{buffer, checks, gates, luau_check, open_project_file, relative_source_path};
use anyhow::{ensure, Context, Result};
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
    process::Command,
    sync::LazyLock,
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
enum Side {
    Server,
    Client,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct TestCompare {
    /// Project-relative UTF-8 Studio log holding one complete paired run.
    path: String,
    /// Side that printed the run.
    side: Side,
    /// Test script name printed in the buffer.
    script: String,
    /// Run ID printed in the buffer.
    run: String,
    /// Baseline method name recorded in the run.
    baseline: String,
    /// Candidate method name recorded in the same run.
    candidate: String,
    /// No-change control method names in the same run, 1 to 8. Their spread with the baseline
    /// sets each group's noise band.
    #[schemars(length(min = 1, max = 8))]
    #[serde(default)]
    controls: Option<Vec<String>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DebugConsole {
    /// Project-relative UTF-8 saved Studio output or console log.
    path: String,
    /// First log line to read, one-based; pass the previous page's next_line. Default 1.
    #[schemars(range(min = 1))]
    start_line: Option<usize>,
    /// Events per page, 1 to 100. Default 20.
    #[schemars(range(min = 1, max = 100))]
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PerformanceAudit {
    /// 1 to 32 project-relative .lua or .luau files, 8 MiB in total.
    #[schemars(length(min = 1, max = 32))]
    paths: Vec<String>,
}

const BYTE_LIMIT: u64 = 8 * 1024 * 1024;

fn read_text(file: fs::File, path: &Path, limit: u64) -> Result<String> {
    let mut text = String::new();
    file.take(limit + 1)
        .read_to_string(&mut text)
        .with_context(|| format!("expected UTF-8 text in {}", path.display()))?;
    ensure!(text.len() as u64 <= limit, "input exceeds the 8 MiB limit");
    Ok(text)
}

pub(crate) fn test_compare(root: &Path, input: TestCompare) -> Result<Value> {
    let (path, file) = open_project_file(root, &input.path, BYTE_LIMIT)?;
    let side = match input.side {
        Side::Server => "SERVER",
        Side::Client => "CLIENT",
    };
    let mut collector = buffer::Collector::new(Some((
        side.to_owned(),
        input.script.clone(),
        input.run.clone(),
    )));
    collector.feed(&read_text(file, &path, BYTE_LIMIT)?);
    let records = collector
        .finish()
        .context("check the saved log, side, script and run")?;
    let mut result = buffer::compare_evidence(
        &records,
        &input.baseline,
        &input.candidate,
        input.controls.as_deref().unwrap_or(&[]),
    )?;
    result["path"] = json!(relative_source_path(root, &path)?);
    result["side"] = json!(side);
    result["script"] = json!(input.script);
    result["run"] = json!(input.run);
    result["baseline"] = json!(input.baseline);
    result["candidate"] = json!(input.candidate);
    Ok(result)
}

static STAMP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\[?\d\d:\d\d:\d\d(?:\.\d+)?\]?\s+").unwrap());
static LEVEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\s*(?:\[FLog::(Error|Warning)\]|\[(ERROR|WARN(?:ING)?)\]|(ERROR|WARN(?:ING)?):)\s*",
    )
    .unwrap()
});
static FRAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^Script ['"]([^'"]+)['"],\s*Line (\d+)(?:\s*-\s*function (.+?))?(?:\s+-\s+(?:Studio|Server|Client)(?:\s+-.*)?)?$"#).unwrap()
});
static LOCATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([A-Za-z_][^:\n]{0,300}):(\d+):\s*(.+)$").unwrap());

fn console_line(raw: &str) -> &str {
    let line = raw.trim();
    if let Some((_, msg)) = line.split_once("[FLog::Output]") {
        return msg.trim();
    }
    if let Some(start) = line
        .find("[FLog::Error]")
        .or_else(|| line.find("[FLog::Warning]"))
    {
        return &line[start..];
    }
    STAMP
        .find(line)
        .map_or(line, |m| line[m.end()..].trim_start())
}

fn marker(line: &str, name: &str) -> bool {
    line.strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.trim_start().starts_with('-'))
}

fn clip(text: &str, max_chars: usize) -> (&str, bool) {
    text.char_indices()
        .nth(max_chars)
        .map_or((text, false), |(end, _)| (&text[..end], true))
}

#[derive(Serialize)]
struct StackFrame<'a> {
    log_line: usize,
    script: &'a str,
    line: u64,
    function: Option<&'a str>,
    truncated: bool,
}

fn stack_frame(line: &str, log_line: usize) -> Option<StackFrame<'_>> {
    let m = FRAME.captures(line)?;
    let (script, shortened) = clip(m.get(1)?.as_str(), 256);
    let function = m.get(3).map(|f| clip(f.as_str(), 128));
    Some(StackFrame {
        log_line,
        script,
        line: m.get(2)?.as_str().parse().ok()?,
        function: function.map(|(name, _)| name),
        truncated: shortened || function.is_some_and(|(_, short)| short),
    })
}

pub(crate) fn debug_console(root: &Path, input: DebugConsole) -> Result<Value> {
    let start = input.start_line.unwrap_or(1);
    let limit = input.limit.unwrap_or(20);
    ensure!(
        start > 0 && (1..=100).contains(&limit),
        "start_line must be positive and limit must be 1–100"
    );
    let (path, file) = open_project_file(root, &input.path, BYTE_LIMIT)?;
    let text = read_text(file, &path, BYTE_LIMIT)?;
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, console_line(l)))
        .peekable();
    let mut events = Vec::new();
    let mut next_line = None;
    while let Some((at, raw)) = lines.next() {
        let level = LEVEL.captures(raw);
        let message = level
            .as_ref()
            .map_or(raw, |m| &raw[m.get(0).unwrap().end()..]);
        let location = LOCATION.captures(message);
        let initial_frame = stack_frame(raw, at);
        let begins = marker(raw, "Stack Begin");
        let followed_by_stack = lines.peek().is_some_and(|(_, l)| marker(l, "Stack Begin"));
        let severity = if let Some(m) = &level {
            let level = m.iter().skip(1).flatten().next().unwrap().as_str();
            if level.eq_ignore_ascii_case("error") {
                "error"
            } else {
                "warning"
            }
        } else if location.is_some() {
            "error"
        } else if begins || initial_frame.is_some() || followed_by_stack {
            "trace"
        } else {
            continue;
        };
        if at >= start && events.len() == limit {
            next_line = Some(at);
            break;
        }
        if followed_by_stack {
            lines.next();
        }
        let mut frames = Vec::new();
        if let Some(f) = initial_frame {
            frames.push(f);
        }
        let mut omitted_frames = 0;
        let mut stack_complete = None;
        if begins || followed_by_stack || !frames.is_empty() {
            stack_complete = Some(false);
            while let Some(&(line, raw)) = lines.peek() {
                if marker(raw, "Stack End") {
                    lines.next();
                    stack_complete = Some(true);
                    break;
                }
                let Some(frame) = stack_frame(raw, line) else {
                    break;
                };
                lines.next();
                if frames.len() < 32 {
                    frames.push(frame);
                } else {
                    omitted_frames += 1;
                }
            }
        }
        if at >= start {
            let (message, message_truncated) = clip(message, 1000);
            let source = location.and_then(|m| Some(json!({"script":m.get(1)?.as_str(),"line":m.get(2)?.as_str().parse::<u64>().ok()?})));
            events.push(json!({"log_line":at,"severity":severity,"message":message,"message_truncated":message_truncated,
                "source":source,"frames":frames,"omitted_frames":omitted_frames,"stack_complete":stack_complete}));
        }
    }
    Ok(json!({"path":relative_source_path(root,&path)?,"events":events,"next_line":next_line}))
}

pub(crate) fn performance_audit(root: &Path, input: PerformanceAudit) -> Result<Value> {
    ensure!(
        (1..=32).contains(&input.paths.len()),
        "select 1–32 project-relative Luau files"
    );
    let temp = tempfile::tempdir()?;
    let scratch = temp.path().canonicalize()?;
    let mut files = BTreeMap::new();
    let mut remaining = BYTE_LIMIT;
    for name in input.paths {
        let (source, file) = open_project_file(root, &name, BYTE_LIMIT)?;
        ensure!(
            matches!(
                source.extension().and_then(|x| x.to_str()),
                Some("lua" | "luau")
            ),
            "expected a Luau file: {name}"
        );
        let relative = relative_source_path(root, &source)?;
        let staged = scratch.join("sources").join(&relative);
        if files.contains_key(&staged) {
            continue;
        }
        let text = read_text(file, &source, remaining)?;
        remaining -= text.len() as u64;
        fs::create_dir_all(staged.parent().unwrap())?;
        fs::write(&staged, text)?;
        files.insert(staged, relative);
    }
    let tools = gates::harness_root().join("tools");
    let rules = tools.join("perf_audit/rules");
    let binary = crate::toolchain::pinned_tool("lute")?;
    let cfg = scratch.join("config.luau");
    fs::write(&cfg, "return { lute = { lint = { globals = {} } } }\n")?;
    let mut command = Command::new(binary);
    command
        .current_dir(&scratch)
        .env("PWD", &scratch)
        .args(["lint", "--no-default-lints", "-r"])
        .arg(&rules)
        .arg("-c")
        .arg(cfg)
        .arg("-j")
        .args(files.keys());
    let (status, output) = luau_check::execute(command, "Lute performance audit")?;
    ensure!(
        status.success(),
        "performance audit failed: {}",
        clip(output.trim(), 800).0
    );
    // Lute prints parse failures before its JSON report and omits those files from items.
    let start = if output.trim_start().starts_with('{') {
        0
    } else {
        output.find("\n{").with_context(|| {
            format!(
                "Lute returned no performance report: {}",
                clip(output.trim(), 600).0
            )
        })? + 1
    };
    let (prefix, body) = output.split_at(start);
    let report: Value = serde_json::from_str(body).context("invalid Lute performance report")?;
    let mut checked = BTreeSet::new();
    let mut findings = Vec::new();
    let parse_line = Regex::new(r"^\((\d+),\s*(\d+)\) - \(\d+,\s*\d+\): (.+)$")?;
    let mut problem_file: Option<&str> = None;
    for line in prefix.lines().filter(|line| !line.is_empty()) {
        if let Some((path, _)) = line
            .strip_prefix("Error linting file '")
            .and_then(|s| s.rsplit_once("': "))
        {
            let original = files
                .get(Path::new(path))
                .context("unexpected parse-error path from Lute")?;
            checked.insert(original.as_str());
            problem_file = Some(original);
        } else if let (Some(path), Some(at)) = (problem_file, parse_line.captures(line)) {
            findings.push(json!({"path":path,"line":at[1].parse::<usize>()?.saturating_add(1),
                "col":at[2].parse::<usize>()?.saturating_add(1),"id":"GATE4","subject":clip(&at[3], 600).0,
                "remedy":"Fix the Luau syntax and rerun the audit.","severity":"error"}));
        } else {
            anyhow::bail!(
                "Lute could not analyze the selected sources: {}",
                clip(line, 600).0
            );
        }
    }
    if problem_file.is_some() && findings.is_empty() {
        anyhow::bail!("Lute could not parse the selected source. Check its syntax and retry.");
    }
    for doc in report["items"]
        .as_array()
        .context("Lute performance report has no file results")?
    {
        let path = Path::new(
            doc["uri"]
                .as_str()
                .context("Lute report has no source path")?,
        );
        let original = files
            .get(path)
            .context("unexpected source path in the Lute report")?;
        ensure!(
            doc["items"].is_array() && checked.insert(original.as_str()),
            "invalid source entry in the Lute performance report"
        );
    }
    ensure!(
        checked.len() == files.len(),
        "Lute did not cover every requested source file"
    );
    let mut lint = checks::lint_findings(&report, &rules)?;
    let count = findings.len() + lint.len();
    let blocked = !findings.is_empty() || lint.iter().any(|f| f.id == "GATE4");
    let is_error = |id: &str| id == "GATE4" || crate::checks::performance_error(id);
    let status = if blocked {
        "blocked"
    } else if lint.iter().any(|f| is_error(&f.id)) {
        "failed"
    } else if count > 0 {
        "advisory"
    } else {
        "clear"
    };
    lint.sort_by_key(|f| (f.id != "GATE4", !is_error(&f.id)));
    for mut row in lint {
        row.path = files
            .get(Path::new(&row.path))
            .context("unexpected path in the performance report")?
            .clone();
        let severity = if is_error(&row.id) {
            "error"
        } else {
            "advisory"
        };
        let mut finding = serde_json::to_value(row)?;
        finding["severity"] = json!(severity);
        findings.push(finding);
    }
    let mut report = json!({"status":status,"paths":files.values().collect::<Vec<_>>(),"finding_count":count,"truncated":count>200,
        "scope":"Static source patterns. Measure the actual workload and confirm equivalent behavior before claiming a performance gain."});
    if count > 200 {
        report["report_path"] = json!(crate::save_report(
            root,
            "performance-audit",
            &json!(findings)
        )?);
        findings.truncate(200);
    }
    report["findings"] = json!(findings);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paired_run_keeps_the_timing_units_and_rejects_unpaired_groups() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let raw = b"HTB1\nR\tcase\tpass\t1\t0\t0\t-\nM\told\tload\tscript\t2\t15\t10\t8\t1\t0\t100\nP\told\tload\tscript\t2\t10\nM\tnew\tload\tscript\t2\t10\t5\t8\t0\t0\t100\n";
        let stream = buffer::encode_records(raw, "SERVER", "Stock", "bench").unwrap();
        fs::write(root.join("bench.log"), stream.join("\n")).unwrap();
        let query = |candidate: &str| {
            serde_json::from_value(json!({"path":"bench.log","side":"SERVER","script":"Stock","run":"bench","baseline":"old","candidate":candidate})).unwrap()
        };
        let report = test_compare(&root, query("new")).unwrap();
        let group = &report["groups"][0];
        assert_eq!(group["base_us"], 7.5);
        assert_eq!(group["delta_us"], -2.5);
        assert_eq!(group["spike_delta"], -1);
        assert_eq!(report["timing_models"][0]["status"], "unavailable");
        assert!(test_compare(&root, query("missing")).is_err());
        let mut repeated = raw.to_vec();
        repeated.extend_from_slice(b"M\tnew\tload\tscript\t2\t10\t5\t8\t0\t0\t100\n");
        assert_eq!(
            buffer::decode(&repeated).unwrap_err().to_string(),
            "conflicting metric"
        );
    }

    #[test]
    fn saved_console_pages_keep_the_error_and_its_stack_together() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::write(root.join("studio.log"), "normal output\n12:34:56.123 [Error] ServerScriptService.Shop:12: bad price\n12:34:56.123 Stack Begin - Studio\nScript 'ServerScriptService.Shop', Line 12 - function buy - Studio\nScript 'ServerScriptService.Cart', Line 10 - Studio\nStack End - Studio\n2026-12-01T00:00:00Z,1,0 [FLog::Output] Warning: cart empty\n").unwrap();
        let query = |start| DebugConsole {
            path: "studio.log".into(),
            start_line: Some(start),
            limit: Some(1),
        };
        let first = debug_console(&root, query(1)).unwrap();
        let event = &first["events"][0];
        assert_eq!(event["log_line"], 2);
        assert_eq!(event["source"]["line"], 12);
        assert_eq!(event["frames"][0]["function"], "buy");
        assert_eq!(event["frames"][1]["script"], "ServerScriptService.Cart");
        assert_eq!(event["stack_complete"], true);
        assert_eq!(first["next_line"], 7);
        let second = debug_console(&root, query(7)).unwrap();
        assert_eq!(second["events"][0]["severity"], "warning");
        assert!(second["next_line"].is_null());
        let long = format!(
            "[Error] {}\nStack Begin\n{}",
            "é".repeat(1200),
            "Script 'Shop', Line 3\n".repeat(35)
        );
        fs::write(root.join("studio.log"), long).unwrap();
        let page = debug_console(&root, query(1)).unwrap();
        let row = &page["events"][0];
        assert_eq!(row["message_truncated"], true);
        assert_eq!(row["message"].as_str().unwrap().chars().count(), 1000);
        assert_eq!(row["omitted_frames"], 3);
        assert_eq!(row["stack_complete"], false);
        fs::remove_file(root.join("studio.log")).unwrap();
        assert!(debug_console(&root, query(1))
            .unwrap_err()
            .to_string()
            .contains("studio.log"));
        assert!(debug_console(
            &root,
            DebugConsole {
                path: "../outside.log".into(),
                ..query(1)
            }
        )
        .is_err());
        #[cfg(unix)]
        {
            let outside = tempfile::NamedTempFile::new().unwrap();
            fs::write(outside.path(), "[Error] other project").unwrap();
            std::os::unix::fs::symlink(outside.path(), root.join("studio.log")).unwrap();
            assert!(debug_console(&root, query(1)).is_err());
        }
    }

    #[test]
    fn audit_runs_the_shipped_rules_and_ignores_project_lute_configuration() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::write(
            root.join(".config.luau"),
            "error('project config executed')",
        )
        .unwrap();
        let subject = "return table.find({1, 2}, 2)\n";
        fs::write(root.join("Lookup.luau"), subject).unwrap();
        let input = || PerformanceAudit {
            paths: vec!["Lookup.luau".into()],
        };
        let report = performance_audit(&root, input()).unwrap();
        assert_eq!(report["status"], "advisory");
        let row = &report["findings"][0];
        assert_eq!(row["id"], "OPT21");
        assert_eq!(row["path"], "Lookup.luau");
        assert_eq!(row["line"], 1);
        assert_eq!(
            fs::read_to_string(root.join("Lookup.luau")).unwrap(),
            subject
        );
        fs::write(root.join("Lookup.luau"), "return 1\n").unwrap();
        assert_eq!(
            performance_audit(&root, input()).unwrap()["status"],
            "clear"
        );
        fs::write(root.join("Lookup.luau"), "local unfinished =\n").unwrap();
        let broken = performance_audit(&root, input()).unwrap();
        assert_eq!(broken["status"], "blocked");
        assert_eq!(broken["findings"][0]["id"], "GATE4");
        assert_eq!(broken["findings"][0]["path"], "Lookup.luau");
    }
}
