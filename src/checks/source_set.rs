//! Rule checks over a Studio `SourceSet`. A loopback host on 127.0.0.1 serves the texts to
//! `tools/rule_host.luau` under a random per-run token and receives its findings, so no script
//! text reaches a file.
use super::{config, lint_findings, report_text, Finding};
use crate::{gates, source::SourceSet};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

/// One finding at a Studio script.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SourceFinding {
    /// Instance path of the script, as the `SourceSet` holds it.
    pub instance_path: String,
    pub line: i64,
    pub col: i64,
    pub id: String,
    pub error: bool,
    pub subject: String,
    pub remedy: String,
}

/// One family's result: the exit status and report text, naming scripts by instance path.
#[derive(Clone, Debug)]
pub struct SourceFamily {
    /// `correctness`, `replication`, `style`, `performance` or `modules`.
    pub name: String,
    /// 0 clear or advisory, 2 blocked or failed, 3 environment unavailable.
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
    pub findings: Vec<SourceFinding>,
    /// What a check that ran had to leave out.
    pub note: Option<String>,
}

/// What to check in a `SourceSet`.
#[derive(Clone, Debug, Default)]
pub struct SourceCheck {
    /// Families to run; empty means all but `modules`, which checks module headers (WRIT66),
    /// typed public functions (WRIT67) and `any` in them (WRIT68, advisory); select it for
    /// harness-owned modules only.
    pub families: Vec<String>,
    /// Instance paths whose scripts and descendants are checked; `None` checks every entry.
    pub selected: Option<Vec<String>>,
    /// Pinned epoch for the DES5 release-date comparison.
    pub now: Option<i64>,
}

const FAMILIES: [&str; 5] = [
    "correctness",
    "replication",
    "style",
    "performance",
    "modules",
];
/// The families a check runs when it names none.
pub(super) const DEFAULT_FAMILIES: [&str; 4] = ["correctness", "replication", "style", "performance"];
const MICROPROFILER: &str = "ReplicatedStorage/Packages/MicroProfiler";

fn tool(family: &str) -> &'static str {
    match family {
        "correctness" => "deny_scan",
        "replication" => "replication_audit",
        "style" => "style_assess",
        "modules" => "module_audit",
        _ => "perf_audit",
    }
}

fn under(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Server, client or package side of a script, from its top-level service.
fn side(path: &str) -> Option<&'static str> {
    let mut parts = path.split('/');
    match parts.next()? {
        "ServerScriptService" | "ServerStorage" => Some("server"),
        "StarterPlayer" | "StarterGui" | "ReplicatedFirst" => Some("client"),
        "ReplicatedStorage" if parts.next() == Some("Packages") => Some("package"),
        _ => None,
    }
}

fn compatible(owner: &str, selected: &str) -> bool {
    owner == selected || (selected == "server" || selected == "client") && owner == "package"
}

fn family(name: &str, status: i32, stdout: String, stderr: String) -> SourceFamily {
    SourceFamily {
        name: name.into(),
        status,
        stdout,
        stderr,
        findings: Vec::new(),
        note: None,
    }
}

/// Names the scripts the copy check could not read, since they do not parse.
fn unparsed_note(reuse: &Value) -> Option<String> {
    let paths: Vec<&str> =
        reuse["unparsed"].as_array()?.iter().filter_map(Value::as_str).collect();
    let more = match paths.len().saturating_sub(5) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let named = paths.iter().take(5).copied().collect::<Vec<_>>().join(", ");
    (!paths.is_empty())
        .then(|| format!("WRIT20 left out scripts that do not parse: {named}{more}"))
}

/// Runs the selected rule families over `set` and returns one result per family, in request
/// order. Script text goes to the rule host over loopback only.
pub fn check_source_set(set: &SourceSet, check: &SourceCheck) -> Result<Vec<SourceFamily>> {
    let mut names: Vec<&str> = Vec::new();
    let requested: Vec<&str> = if check.families.is_empty() {
        DEFAULT_FAMILIES.to_vec()
    } else {
        check.families.iter().map(String::as_str).collect()
    };
    for name in requested {
        anyhow::ensure!(
            FAMILIES.contains(&name),
            "families accept: correctness,replication,style,performance,modules"
        );
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let selected: Vec<usize> = (0..set.entries.len())
        .filter(|&i| {
            check.selected.as_ref().is_none_or(|roots| {
                roots
                    .iter()
                    .any(|root| under(&set.entries[i].instance_path, root))
            })
        })
        .collect();
    anyhow::ensure!(
        !selected.is_empty(),
        "no scripts in the selected instance paths"
    );

    let lute = gates::bundled_tool("lute");
    let mut results: Vec<Option<SourceFamily>> = vec![None; names.len()];
    let mut jobs = Vec::new();
    let mut reuse = false;
    for (slot, &name) in names.iter().enumerate() {
        let tool = tool(name);
        if !lute.exists() {
            results[slot] = Some(if name == "correctness" {
                family(
                    name,
                    3,
                    "Install the harness toolchain, verify it, and retry\n".into(),
                    String::new(),
                )
            } else {
                family(
                    name,
                    3,
                    format!(
                        "{tool}: BLOCKED (ENV)\n\nENV|lute-absent|install the harness toolchain\n"
                    ),
                    String::new(),
                )
            });
            continue;
        }
        let base = gates::harness_root().join("tools").join(tool);
        if name == "correctness" {
            let o = Command::new(&lute)
                .arg("run")
                .arg(base.join("check_table.luau"))
                .output()?;
            if !o.status.success() || !o.stdout.starts_with(b"ok ") {
                results[slot] = Some(family(
                    name,
                    2,
                    String::new(),
                    format!("Fix {} → retry.\n", base.join("deny_table.luau").display()),
                ));
                continue;
            }
        }
        let entries: Vec<usize> = selected
            .iter()
            .copied()
            .filter(|&i| name != "style" || !under(&set.entries[i].instance_path, MICROPROFILER))
            .collect();
        if entries.is_empty() {
            results[slot] = Some(family(name, 0, String::new(), String::new()));
            continue;
        }
        if name == "style" && !gates::cache().join("api_globals.luau").exists() {
            results[slot] = Some(family(
                name,
                3,
                String::new(),
                "style_assess: BLOCKED\n\n0|0|GATE4|required API globals unavailable for style rules|run harness api --emit-globals, then retry\n".into(),
            ));
            continue;
        }
        reuse |= name == "style";
        let cfg = config(tool, check.now.map(|n| n.to_string()).as_deref())?;
        jobs.push((slot, name, entries, cfg));
    }
    if jobs.is_empty() {
        return Ok(results.into_iter().flatten().collect());
    }

    // WRIT20 candidates: every script on a side that a selected style script can reuse from.
    let style_entries: Vec<usize> = jobs
        .iter()
        .find(|(_, name, _, _)| *name == "style")
        .map(|(_, _, entries, _)| entries.clone())
        .unwrap_or_default();
    let sides: Vec<&str> = style_entries
        .iter()
        .filter_map(|&i| side(&set.entries[i].instance_path))
        .collect();
    let mut candidates: Vec<usize> = if reuse && !sides.is_empty() {
        (0..set.entries.len())
            .filter(|&i| {
                let path = &set.entries[i].instance_path;
                !under(path, MICROPROFILER)
                    && side(path).is_some_and(|s| sides.iter().any(|w| compatible(s, w)))
            })
            .collect()
    } else {
        Vec::new()
    };
    candidates.sort_by_key(|&i| {
        let path = &set.entries[i].instance_path;
        (
            side(path) != Some("package"),
            style_entries.contains(&i),
            path.clone(),
            i,
        )
    });

    let payload = json!({
        "entries": set.entries.iter().map(|e| {
            let mut v = json!({"path": e.instance_path, "class": e.class_name, "text": &*e.text});
            if let Some(run) = &e.run_context {
                v["run"] = json!(run);
            }
            v
        }).collect::<Vec<_>>(),
        "jobs": jobs.iter().map(|(_, name, entries, cfg)| json!({
            "tool": tool(name),
            "config": cfg.to_string_lossy(),
            "entries": entries.iter().map(|i| i + 1).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "reuse": candidates.iter().map(|i| i + 1).collect::<Vec<_>>(),
    });
    let reply = match host(serde_json::to_vec(&payload)?) {
        Ok(reply) => reply,
        Err(error) => {
            let detail = error.to_string();
            json!({"jobs": jobs.iter().map(|(_, name, _, _)| json!({
                "tool": tool(name), "documents": [], "errors": [detail],
            })).collect::<Vec<_>>(), "reuse": {"rows": [], "errors": [detail]}})
        }
    };

    // Correctness and performance share the OPT15 and OPT20 pairing checks. When both run,
    // correctness reports the finding, as an error.
    let mut judged = HashSet::new();
    for (slot, name, _, _) in &jobs {
        let tool = tool(name);
        let job = reply["jobs"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|j| j["tool"] == tool)
            .cloned()
            .unwrap_or_else(
                || json!({"documents": [], "errors": ["rule host returned no result"]}),
            );
        let errors: Vec<&str> = job["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if !errors.is_empty() {
            let e = errors.join("\n");
            results[*slot] = Some(if *name == "correctness" {
                family(
                    name,
                    2,
                    String::new(),
                    format!(
                        "deny_scan: BLOCKED\n\n0|0|GATE4|required checker failed|{}\n",
                        e.trim()
                            .replace('|', "/")
                            .chars()
                            .take(500)
                            .collect::<String>()
                    ),
                )
            } else {
                family(
                    name,
                    2,
                    String::new(),
                    format!(
                        "{tool}: BLOCKED\n\nlint output unparseable: {}\n",
                        e.chars().take(200).collect::<String>()
                    ),
                )
            });
            continue;
        }
        if *name == "correctness" && !gates::cache().join("api_globals.luau").exists() {
            results[*slot] = Some(family(
                name,
                3,
                String::new(),
                "Generate API globals, verify them, and retry: harness api --emit-globals\n".into(),
            ));
            continue;
        }
        let documents: Vec<Value> = job["documents"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|doc| {
                let index = doc["entry"].as_u64().unwrap_or(0) as usize;
                let path = index
                    .checked_sub(1)
                    .and_then(|i| set.entries.get(i))
                    .map(|e| e.instance_path.clone())
                    .unwrap_or_default();
                json!({"uri": path, "items": doc["items"].as_array().cloned().unwrap_or_default()})
            })
            .collect();
        let rules = gates::harness_root().join("tools").join(tool).join("rules");
        let mut findings = lint_findings(&json!({"items": documents}), &rules)?;
        if *name == "style" {
            match writ20(set, &candidates, &style_entries, &reply["reuse"]) {
                Ok(found) => findings.extend(found),
                Err(e) => {
                    results[*slot] = Some(family(
                        name,
                        2,
                        String::new(),
                        format!(
                            "style_assess: BLOCKED\n\nGATE4|required reuse check failed|{}\n",
                            e.to_string().chars().take(200).collect::<String>()
                        ),
                    ));
                    continue;
                }
            }
        }
        let key = |f: &Finding| (f.path.clone(), f.line, f.col, f.id.clone(), f.subject.clone());
        match *name {
            "correctness" => judged.extend(findings.iter().map(key)),
            "performance" => findings.retain(|f| !judged.contains(&key(f))),
            _ => {}
        }
        let (status, stdout, stderr) = report_text(
            tool,
            findings.clone(),
            *name == "performance",
            &|p: &str| p.to_owned(),
        );
        let mut result = family(name, status, stdout, stderr);
        if *name == "style" {
            result.note = unparsed_note(&reply["reuse"]);
        }
        result.findings = findings
            .into_iter()
            .map(|f| SourceFinding {
                instance_path: f.path,
                line: f.line,
                col: f.col,
                error: if *name == "performance" {
                    super::performance_error(&f.id)
                } else {
                    f.disposition <= 1
                },
                id: f.id,
                subject: f.subject,
                remedy: f.remedy,
            })
            .collect();
        results[*slot] = Some(result);
    }
    Ok(results.into_iter().flatten().collect())
}

fn writ20(
    set: &SourceSet,
    candidates: &[usize],
    selected: &[usize],
    reply: &Value,
) -> Result<Vec<Finding>> {
    let errors: Vec<&str> = reply["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    anyhow::ensure!(errors.is_empty(), "{}", errors.join("; "));
    // Rows arrive in candidate order, which puts packages first and selected scripts last.
    let mut rows: Vec<(usize, i64, i64, String)> = Vec::new();
    for row in reply["rows"].as_array().into_iter().flatten() {
        let index = row[0].as_u64().context("invalid reuse index")? as usize;
        let entry = index.checked_sub(1).context("invalid reuse index")?;
        anyhow::ensure!(candidates.contains(&entry), "invalid reuse index");
        rows.push((
            entry,
            row[1].as_i64().context("invalid reuse line")?,
            row[2].as_i64().context("invalid reuse column")?,
            row[3]
                .as_str()
                .context("invalid reuse fingerprint")?
                .to_owned(),
        ));
    }
    let mut groups: HashMap<String, Vec<(usize, i64, &str)>> = HashMap::new();
    let mut findings = Vec::new();
    for (entry, line, col, print) in rows {
        let path = &set.entries[entry].instance_path;
        let own = side(path).context("invalid scope")?;
        let owners = groups.entry(print).or_default();
        if let Some(owner) = owners.iter().find(|(_, _, s)| compatible(s, own)) {
            if selected.contains(&entry) && own != "package" {
                findings.push(Finding {
                    path: path.clone(),
                    line,
                    col,
                    id: "WRIT20".into(),
                    disposition: super::disposition("WRIT20"),
                    subject: "duplicate function".into(),
                    remedy: format!(
                        "reuse {}:{}; check state and API ownership, and from an inner loop call the owner once per batch (style.md#function-use-and-calls)",
                        set.entries[owner.0].instance_path, owner.1
                    ),
                });
            }
        }
        owners.push((entry, line, own));
    }
    Ok(findings)
}

/// Serves `payload` to one rule host run and returns the findings it posts back.
fn host(payload: Vec<u8>) -> Result<Value> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let token = uuid::Uuid::new_v4().simple().to_string();
    let url = format!("http://127.0.0.1:{port}/{token}");
    let done = Arc::new(AtomicBool::new(false));
    let posted: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let server = {
        let done = done.clone();
        let posted = posted.clone();
        let token = token.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                if done.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(stream) = stream {
                    let _ = serve(stream, &token, &payload, &posted);
                }
            }
        })
    };
    let tools = gates::harness_root().join("tools");
    let output = Command::new(gates::bundled_tool("lute"))
        .arg("run")
        .arg(tools.join("rule_host.luau"))
        .arg(&tools)
        .arg(&url)
        .output();
    done.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(("127.0.0.1", port));
    let _ = server.join();
    let output = output?;
    let body = posted.lock().unwrap().take();
    match body {
        Some(body) if output.status.success() => {
            serde_json::from_slice(&body).context("rule host posted invalid findings")
        }
        _ => {
            let detail = if output.stderr.is_empty() {
                &output.stdout
            } else {
                &output.stderr
            };
            anyhow::bail!(
                "rule host failed: {}",
                String::from_utf8_lossy(detail).trim()
            )
        }
    }
}

fn serve(
    stream: TcpStream,
    token: &str,
    payload: &[u8],
    posted: &Mutex<Option<Vec<u8>>>,
) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_owned();
    let target = parts.next().unwrap_or("").to_owned();
    let mut length = 0usize;
    let mut chunked = false;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            if name == "content-length" {
                length = value.trim().parse().unwrap_or(0);
            } else if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked")
            {
                chunked = true;
            }
        }
    }
    let mut body = Vec::new();
    if chunked {
        loop {
            let mut size = String::new();
            reader.read_line(&mut size)?;
            let size = usize::from_str_radix(size.trim().split(';').next().unwrap_or("0"), 16)?;
            let mut chunk = vec![0; size + 2];
            reader.read_exact(&mut chunk)?;
            if size == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..size]);
        }
    } else {
        body.resize(length, 0);
        reader.read_exact(&mut body)?;
    }
    let mut stream = stream;
    let respond = |stream: &mut TcpStream, status: &str, body: &[u8]| -> Result<()> {
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )?;
        stream.write_all(body)?;
        stream.flush()?;
        Ok(())
    };
    if method == "GET" && target == format!("/{token}/sources") {
        respond(&mut stream, "200 OK", payload)?;
    } else if method == "POST" && target == format!("/{token}/findings") {
        *posted.lock().unwrap() = Some(body);
        respond(&mut stream, "200 OK", b"{}")?;
    } else {
        respond(&mut stream, "403 Forbidden", b"{}")?;
    }
    let _ = stream.shutdown(Shutdown::Both);
    Ok(())
}
