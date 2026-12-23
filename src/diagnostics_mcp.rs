use crate::{buffer, checks, open_project_file, relative_source_path};
use anyhow::{bail, ensure, Context, Result};
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::Path,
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
    /// Place name from the AGENTS.md places block. When set and the place is open in Studio,
    /// each frame names its enclosing function from the language server's Document Symbol.
    #[schemars(length(min = 1, max = 128))]
    place: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PerformanceAudit {
    /// Studio id from list_roblox_studios; the scripts are read from its stopped Edit place.
    #[schemars(length(min = 1, max = 128))]
    studio_id: String,
    /// 1 to 32 escaped `/`-joined instance paths, such as `ServerScriptService/Services/Shop`;
    /// each script and its descendants are checked.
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
static TRACEBACK_FRAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^([^:]+):(\d+)(?:\s+function (.+?))?(?:\s+-\s+(?:Studio|Server|Client)(?:\s+-.*)?)?$",
    )
    .unwrap()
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

struct StackFrame<'a> {
    script: &'a str,
    line: u64,
    function: Option<&'a str>,
}

fn frame<'a>(line: &'a str, pattern: &Regex) -> Option<StackFrame<'a>> {
    let m = pattern.captures(line)?;
    Some(StackFrame {
        script: m.get(1)?.as_str(),
        line: m.get(2)?.as_str().parse().ok()?,
        function: m.get(3).map(|name| name.as_str()),
    })
}

/// The `/`-joined instance path of a dot-joined console script name, segments escaped the way
/// `Codec.instancePath` does. Studio prints names joined with dots, so a name that holds a dot
/// splits there.
fn instance_path(script: &str) -> String {
    let script = script.strip_prefix("game.").unwrap_or(script);
    script
        .split('.')
        .map(crate::studio_write::escape_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn site(script: &str, line: u64) -> String {
    format!("{}:{line}", clip(&instance_path(script), 256).0)
}

/// Innermost function or method symbol containing `line`, from a Document Symbol outline.
fn enclosing(outline: &[Value], line: u64) -> Option<String> {
    outline
        .iter()
        .filter(|row| matches!(row["kind"].as_str(), Some("function" | "method" | "constructor")))
        .filter(|row| {
            let first = row["line"].as_u64().unwrap_or(0);
            let last = row["end_line"].as_u64().unwrap_or(first);
            first <= line && line <= last
        })
        .max_by_key(|row| (row["depth"].as_u64().unwrap_or(0), row["line"].as_u64().unwrap_or(0)))
        .and_then(|row| {
            let name = row["name"].as_str()?;
            Some(match row["container"].as_str() {
                Some(container) if !name.contains(['.', ':']) => format!("{container}.{name}"),
                _ => name.to_string(),
            })
        })
}

/// Document Symbol outlines by instance path, fetched once per script.
struct Outlines<'a> {
    root: &'a Path,
    place: Option<&'a str>,
    cached: HashMap<String, Option<Vec<Value>>>,
    /// The first broker failure; later lookups are skipped.
    failure: Option<String>,
}

impl Outlines<'_> {
    fn function(&mut self, script: &str, line: u64) -> Option<String> {
        let place = self.place?;
        if self.failure.is_some() {
            return None;
        }
        let path = instance_path(script);
        if !self.cached.contains_key(&path) {
            let args = json!({"place": place, "kind": "document", "path": path, "limit": 500});
            let outline = match crate::lsp::query(self.root, "symbols", args) {
                Ok(result) => result["items"].as_array().cloned(),
                Err(error) => {
                    let text = format!("{error:#}");
                    // A script the place lacks is no reason to stop naming the others.
                    if !text.starts_with("not-found") && !text.starts_with("ambiguous") {
                        self.failure = Some(text);
                    }
                    None
                }
            };
            self.cached.insert(path.clone(), outline);
        }
        enclosing(self.cached[&path].as_deref()?, line)
    }
}

#[derive(Eq, Hash, PartialEq, Serialize)]
struct ConsoleEvent<'a> {
    severity: &'static str,
    message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    frames: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stack_complete: Option<bool>,
    #[serde(skip_serializing_if = "is_zero")]
    omitted_frames: usize,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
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
    let mut outlines = Outlines {
        root,
        place: input.place.as_deref(),
        cached: HashMap::new(),
        failure: None,
    };
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(i, l)| (i + 1, console_line(l)))
        .peekable();
    let mut events = HashMap::new();
    while let Some((at, raw)) = lines.next() {
        let level = LEVEL.captures(raw);
        let message = level
            .as_ref()
            .map_or(raw, |m| &raw[m.get(0).unwrap().end()..]);
        let location = LOCATION.captures(message);
        let initial_frame = frame(raw, &FRAME);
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
        let mut source = location
            .as_ref()
            .and_then(|m| Some(site(m.get(1)?.as_str(), m.get(2)?.as_str().parse().ok()?)));
        let mut message = location
            .as_ref()
            .map_or(message, |m| m.get(3).unwrap().as_str());
        let mut frames = Vec::new();
        let mut omitted_frames = 0;
        let mut add_frame = |frame: StackFrame<'_>| {
            if frames.len() == 32 {
                omitted_frames += 1;
                return;
            }
            let mut location = site(frame.script, frame.line);
            if frames.is_empty() && source.as_ref() == Some(&location) {
                source = None;
            }
            let named = outlines.function(frame.script, frame.line);
            if let Some(function) = named.as_deref().or(frame.function) {
                location.push(' ');
                location.push_str(clip(function, 128).0);
            }
            frames.push(location);
        };
        if let Some(f) = initial_frame {
            message = "";
            add_frame(f);
        }
        while let Some(f) = lines
            .peek()
            .and_then(|(_, raw)| frame(raw, &TRACEBACK_FRAME))
        {
            if let Some(inner) = LOCATION.captures(message) {
                if inner.get(1).unwrap().as_str() == f.script
                    && inner.get(2).unwrap().as_str().parse::<u64>().ok() == Some(f.line)
                {
                    message = inner.get(3).unwrap().as_str();
                }
            }
            lines.next();
            add_frame(f);
        }
        let stack_begin = lines.peek().is_some_and(|(_, l)| marker(l, "Stack Begin"));
        if stack_begin {
            lines.next();
        }
        let mut stack_complete = (begins || stack_begin).then_some(false);
        while let Some(&(_, raw)) = lines.peek() {
            if marker(raw, "Stack End") {
                lines.next();
                stack_complete = None;
                break;
            }
            let Some(f) = frame(raw, &FRAME) else { break };
            lines.next();
            add_frame(f);
        }

        let event = ConsoleEvent {
            severity,
            message,
            source,
            frames,
            stack_complete,
            omitted_frames,
        };
        let (_, last, count) = events.entry(event).or_insert((at, at, 0));
        *last = at;
        *count += 1;
    }
    let mut ordered: Vec<_> = events
        .into_iter()
        .filter(|(_, (first, _, _))| *first >= start)
        .collect();
    ordered.sort_unstable_by_key(|(_, (first, _, _))| *first);
    let next_line = ordered.get(limit).map(|(_, (first, _, _))| *first);
    let mut page = Vec::new();
    for (event, (first, last, count)) in ordered.into_iter().take(limit) {
        let (message, truncated) = clip(event.message, 1000);
        let mut row = serde_json::to_value(ConsoleEvent { message, ..event })?;
        row["first_log_line"] = json!(first);
        row["last_log_line"] = json!(last);
        row["count"] = json!(count);
        if truncated {
            row["message_truncated"] = json!(true);
        }
        page.push(row);
    }
    let mut out =
        json!({"path":relative_source_path(root,&path)?,"events":page,"next_line":next_line});
    if let Some(place) = &input.place {
        out["functions"] = match &outlines.failure {
            Some(error) => json!({"place": place, "status": "unavailable", "error": error}),
            None => json!({"place": place, "status": "named", "scripts": outlines.cached.len()}),
        };
    }
    Ok(out)
}

pub(crate) fn performance_audit(root: &Path, input: PerformanceAudit) -> Result<Value> {
    ensure!(
        (1..=32).contains(&input.paths.len()),
        "select 1–32 instance paths"
    );
    let target = crate::studio_write::StudioTarget {
        studio_id: input.studio_id,
        mcp_cmd: None,
    };
    let mut rpc = target.connect()?;
    let set = rpc.read_sources(
        &crate::source::Scope::Roots(input.paths.clone()),
        &mut crate::source::SourceCache::new(),
    )?;
    audit_set(root, &set, input.paths)
}

/// The performance family over the `selected` instance paths of `set`, as the tool reports it.
pub(crate) fn audit_set(
    root: &Path,
    set: &crate::source::SourceSet,
    selected: Vec<String>,
) -> Result<Value> {
    let families = checks::check_source_set(
        set,
        &checks::SourceCheck {
            families: vec!["performance".into()],
            selected: Some(selected.clone()),
            now: None,
        },
    )?;
    let family = families
        .into_iter()
        .next()
        .context("the performance family returned no result")?;
    let output = format!("{}{}", family.stdout, family.stderr);
    if family.status == 3 {
        bail!("performance audit unavailable: {}", clip(output.trim(), 600).0);
    }
    let is_error = |id: &str| id == "GATE4" || crate::checks::performance_error(id);
    let mut lint = family.findings;
    // A script the checker cannot parse blocks the audit as one GATE4 finding.
    if lint.is_empty() && family.status != 0 {
        let named = Regex::new(r"Error linting file '([^']+)'")
            .unwrap()
            .captures(&output)
            .map(|c| c[1].to_string());
        lint.push(checks::SourceFinding {
            instance_path: named.unwrap_or_else(|| selected.first().cloned().unwrap_or_default()),
            line: 0,
            col: 0,
            id: "GATE4".into(),
            error: true,
            subject: "required checker failed".into(),
            remedy: clip(output.trim(), 800).0.to_string(),
        });
    }
    let count = lint.len();
    let blocked = lint.iter().any(|f| f.id == "GATE4");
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
    let findings: Vec<Value> = lint
        .into_iter()
        .map(|f| {
            json!({"path": f.instance_path, "line": f.line, "col": f.col, "id": f.id,
                   "subject": f.subject, "remedy": f.remedy,
                   "severity": if is_error(&f.id) { "error" } else { "advisory" }})
        })
        .collect();
    let mut findings = findings;
    let mut report = json!({"status":status,"paths":selected,"finding_count":count,"truncated":count>200,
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
            place: None,
        };
        let first = debug_console(&root, query(1)).unwrap();
        let event = &first["events"][0];
        assert_eq!(event["first_log_line"], 2);
        assert_eq!(event["last_log_line"], 2);
        assert_eq!(event["count"], 1);
        assert_eq!(event["message"], "bad price");
        assert!(event.get("source").is_none());
        assert_eq!(event["frames"][0], "ServerScriptService/Shop:12 buy");
        assert_eq!(event["frames"][1], "ServerScriptService/Cart:10");
        let old_event = json!({
            "log_line": 2, "severity": "error", "message": "ServerScriptService.Shop:12: bad price",
            "message_truncated": false, "source": {"script": "ServerScriptService.Shop", "line": 12},
            "frames": [
                {"log_line": 4, "script": "ServerScriptService.Shop", "line": 12, "function": "buy", "truncated": false},
                {"log_line": 5, "script": "ServerScriptService.Cart", "line": 10, "function": null, "truncated": false}
            ], "omitted_frames": 0, "stack_complete": true
        });
        let (old_bytes, new_bytes) = (old_event.to_string().len(), event.to_string().len());
        println!("console fixture bytes {old_bytes} -> {new_bytes}");
        assert!(new_bytes * 2 <= old_bytes);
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
    fn embedded_tracebacks_keep_the_origin_and_repeated_warnings_fold_across_pages() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let log = format!(
            "{}[Error] ServerScriptService.Driver:20: ServerScriptService.Origin:11: CHECK bad value\n\
            ServerScriptService.Origin:11 function verify\nServerScriptService.Driver:18\n\
            Stack Begin - Studio\nScript 'ServerScriptService.Driver', Line 20 - Studio\nStack End - Studio\n{}",
            "[Warning] repeated\n".repeat(500),
            "[Warning] repeated\n".repeat(500)
        );
        fs::write(root.join("studio.log"), log).unwrap();
        let query = |start_line| DebugConsole {
            path: "studio.log".into(),
            start_line,
            limit: Some(1),
            place: None,
        };
        let first = debug_console(&root, query(None)).unwrap();
        assert_eq!(first["events"][0]["count"], 1000);
        assert_eq!(first["events"][0]["first_log_line"], 1);
        assert_eq!(first["events"][0]["last_log_line"], 1006);
        assert_eq!(first["next_line"], 501);
        let second = debug_console(&root, query(Some(501))).unwrap();
        let error = &second["events"][0];
        assert_eq!(error["message"], "CHECK bad value");
        assert_eq!(error["frames"][0], "ServerScriptService/Origin:11 verify");
        assert_eq!(error["source"], "ServerScriptService/Driver:20");
        assert!(second["next_line"].is_null());
    }

    #[test]
    fn audit_runs_the_shipped_rules_over_a_source_set() {
        use crate::source::{SourceEntry, SourceSet};
        if !crate::gates::bundled_tool("lute").is_file() {
            println!("UNRUN|performance audit requires tools/bin/lute");
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let set = |text: &str| SourceSet {
            place_id: 1,
            entries: vec![SourceEntry {
                instance_path: "ReplicatedStorage/Lookup".into(),
                class_name: "ModuleScript".into(),
                run_context: None,
                digest: crate::source_digest::digest(text.as_bytes()),
                text: text.into(),
            }],
        };
        let paths = || vec!["ReplicatedStorage/Lookup".to_string()];
        let report = audit_set(&root, &set("return table.find({1, 2}, 2)\n"), paths()).unwrap();
        assert_eq!(report["status"], "advisory");
        let row = &report["findings"][0];
        assert_eq!(row["id"], "OPT21");
        assert_eq!(row["path"], "ReplicatedStorage/Lookup");
        assert_eq!(row["line"], 1);
        assert_eq!(audit_set(&root, &set("return 1\n"), paths()).unwrap()["status"], "clear");
        let broken = audit_set(&root, &set("local unfinished =\n"), paths()).unwrap();
        assert_eq!(broken["status"], "blocked");
        assert_eq!(broken["findings"][0]["id"], "GATE4");
        assert_eq!(broken["findings"][0]["path"], "ReplicatedStorage/Lookup");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }
}
