//! Lines that show a `check studio` report: one per script, one per new finding, and one that
//! says whether types were checked. The default output, the edit hook and `check_written` share
//! the finding lines.
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// One line for a new finding, or for why a script or a half of the check was not judged.
pub(super) struct Row {
    pub(super) text: String,
    /// Names an advisory or a notice, which the hook returns once per session. None for errors.
    pub(super) once: Option<String>,
    /// False for a missing script and a checker that did not run.
    pub(super) finding: bool,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// Why the language server did not answer, when it did not.
pub(super) fn lsp_row(report: &Value) -> Option<Row> {
    let error = report["lsp"]["error"].as_str()?;
    let status = report["lsp"]["status"].as_str().unwrap_or("unavailable");
    let line = format!("lsp {status}: {error}");
    Some(Row {
        once: Some(line.clone()),
        text: line,
        finding: false,
    })
}

/// The report's new findings, its missing scripts and the rule families that did not run.
pub(super) fn rows(report: &Value) -> Vec<Row> {
    // An advisory is the same one while its line reads the same, wherever edits move it.
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut advisory = |path: &str, line: &Value, what: String| {
        let index = line.as_u64().unwrap_or(1).max(1) as usize - 1;
        let read = report["lines"][path][index]
            .as_str()
            .map_or_else(|| line.to_string(), str::to_string);
        let key = format!("{path}\n{read}\n{what}");
        let count = seen.entry(key.clone()).or_insert(0);
        *count += 1;
        Some(format!("{key}\n{count}"))
    };
    let mut rows = Vec::new();
    for item in list(&report["lsp"]["items"]).filter(|item| item["new"] != false) {
        let (path, severity) = (text(&item["path"]), text(&item["severity"]));
        let message = text(&item["message"]);
        rows.push(Row {
            text: format!(
                "{path}:{}:{} {severity} {message}",
                item["line"], item["column"]
            ),
            once: match severity {
                "error" => None,
                _ => advisory(path, &item["line"], message.to_string()),
            },
            finding: true,
        });
    }
    for missing in list(&report["missing"]) {
        rows.push(Row {
            text: format!(
                "missing {}: {}",
                text(&missing["spec"]),
                text(&missing["reason"])
            ),
            once: None,
            finding: false,
        });
    }
    for family in list(&report["rules"]) {
        for f in list(&family["findings"]).filter(|f| f["new"] != false) {
            let (path, id) = (text(&f["instance_path"]), text(&f["id"]));
            let what = format!("{id} {} | {}", text(&f["subject"]), text(&f["remedy"]));
            let error = f["error"] == true;
            rows.push(Row {
                text: format!(
                    "{path}:{}:{} {} {what}",
                    f["line"],
                    f["col"],
                    if error { "error" } else { "advisory" }
                ),
                once: if error {
                    None
                } else {
                    advisory(path, &f["line"], what)
                },
                finding: true,
            });
        }
        if list(&family["findings"]).next().is_none() && family["status"] != 0 {
            let line = format!("{}: {}", text(&family["family"]), text(&family["report"]));
            rows.push(Row {
                // Status 3 is a checker this machine cannot run; status 2 is one that failed.
                once: (family["status"] == 3).then(|| line.clone()),
                text: line,
                finding: false,
            });
        }
        if let Some(note) = family["note"].as_str() {
            rows.push(Row {
                text: format!("{}: {note}", text(&family["family"])),
                once: Some(note.to_string()),
                finding: false,
            });
        }
    }
    rows
}

/// New errors, old errors and advisories, old and new, of each script in the report.
fn counts(report: &Value) -> BTreeMap<&str, [u64; 3]> {
    let mut out: BTreeMap<&str, [u64; 3]> = list(&report["paths"])
        .map(|path| (text(path), [0; 3]))
        .collect();
    let items = list(&report["lsp"]["items"]).map(|item| {
        (
            text(&item["path"]),
            item["severity"] == "error",
            &item["new"],
        )
    });
    let findings = list(&report["rules"])
        .flat_map(|family| list(&family["findings"]))
        .map(|f| (text(&f["instance_path"]), f["error"] == true, &f["new"]));
    for (path, error, new) in items.chain(findings) {
        let slot = match (error, *new != false) {
            (true, true) => 0,
            (true, false) => 1,
            (false, _) => 2,
        };
        out.entry(path).or_default()[slot] += 1;
    }
    out
}

/// Whether the language server checked types, with its totals, or why it did not.
fn types_line(report: &Value) -> String {
    let lsp = &report["lsp"];
    if !lsp["errors"].is_u64() {
        return format!("types: not checked: {}", text(&lsp["error"]));
    }
    let mut line = format!(
        "types: checked|new_errors={}|old_errors={}|warnings={}",
        lsp["new_errors"],
        lsp["baseline"]["errors"].as_u64().unwrap_or(0),
        lsp["warnings"]
    );
    if lsp["truncated"] == true {
        let shown = list(&lsp["items"]).count();
        line.push_str(&format!(
            "|the rows cover {shown} of {} diagnostics",
            lsp["total"]
        ));
    }
    if let Some(stale) = report["stale"].as_str() {
        line.push_str(&format!("|{stale}: the last Edit snapshot was checked"));
    }
    if let Some(warning) = lsp["warning"].as_str() {
        line.push_str(&format!("|{warning}"));
    }
    line
}

/// The default output. `summary` leaves out the finding rows.
pub(super) fn print(report: &Value, summary: bool) -> String {
    let families = |status: i64| {
        list(&report["rules"])
            .any(|f| f["status"] == status && list(&f["findings"]).next().is_none())
    };
    let mut lines = Vec::new();
    for (path, [new, old, advisories]) in counts(report) {
        let status = if new > 0 || families(2) {
            "blocked"
        } else if !report["lsp"]["errors"].is_u64() {
            "unrun"
        } else if families(3) {
            "unavailable"
        } else {
            "clear"
        };
        lines.push(format!(
            "{path}|{status}|new_errors={new}|old_errors={old}|advisories={advisories}"
        ));
    }
    lines.extend(
        rows(report)
            .into_iter()
            .filter(|row| !(summary && row.finding))
            .map(|row| row.text),
    );
    lines.push(types_line(report));
    lines.join("\n")
}
