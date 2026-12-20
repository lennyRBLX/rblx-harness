//! Per-project luau-lsp broker and its clients: `harness lsp`, the MCP language-server tools and
//! the session-start check. The broker's socket, lock and pid live under
//! `~/.cache/harness/lsp/`; none of them holds script text.
mod broker;
mod docs;
mod features;
pub mod paths;
mod server;

use anyhow::{anyhow, bail, Context as _, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const BASE_PORT: u64 = 20000;
pub const PORT_SPAN: u64 = 12768;
const IDLE: Duration = Duration::from_secs(600);

/// The plugin port of a place: 20000 + PlaceId % 12768.
pub fn port(place_id: u64) -> u16 {
    (BASE_PORT + place_id % PORT_SPAN) as u16
}

/// The broker's files for one project.
pub struct BrokerFiles {
    pub dir: PathBuf,
    pub socket: PathBuf,
    pub lock: PathBuf,
    pub pid: PathBuf,
}

impl BrokerFiles {
    pub fn new(home: &Path, project: &Path) -> Result<Self> {
        let project = project
            .canonicalize()
            .unwrap_or_else(|_| project.to_path_buf());
        let key = hex::encode(Sha256::digest(project.to_string_lossy().as_bytes()));
        let key = &key[..12];
        let dir = home.join(".cache/harness/lsp");
        Ok(Self {
            socket: dir.join(format!("{key}.sock")),
            lock: dir.join(format!("{key}.lock")),
            pid: dir.join(format!("{key}.pid")),
            dir,
        })
    }
}

/// GET `/info` from a place's plugin port; None when nothing answers.
pub fn probe_info(port: u16, timeout: Duration) -> Option<Value> {
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&address, timeout).ok()?;
    stream.set_read_timeout(Some(timeout)).ok()?;
    stream.set_write_timeout(Some(timeout)).ok()?;
    write!(
        stream,
        "GET /info HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response);
    let text = String::from_utf8_lossy(&response);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") {
        return None;
    }
    serde_json::from_str(body.trim()).ok()
}

/// Sends one request to the broker and returns its result.
pub fn send(socket: &Path, request: &Value, timeout: Duration) -> Result<Value> {
    let mut stream = UnixStream::connect(socket)
        .map_err(|e| anyhow!("lsp-broker-unreachable: {} ({e})", socket.display()))?;
    stream.set_read_timeout(Some(timeout))?;
    writeln!(stream, "{request}")?;
    stream.flush()?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).map_err(|e| {
        anyhow!(
            "lsp-broker-timeout: no answer in {} s ({e})",
            timeout.as_secs()
        )
    })?;
    let reply: Value = serde_json::from_str(line.trim())
        .map_err(|_| anyhow!("lsp-broker-closed: the broker closed the connection"))?;
    if reply["ok"] == true {
        Ok(reply["result"].clone())
    } else {
        bail!("{}", reply["error"].as_str().unwrap_or("lsp-broker-error"))
    }
}

/// How `ensure_broker` found the broker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Broker {
    Running,
    Started,
    /// Spawned but not answering yet.
    Starting,
}

fn spawn_broker(exe: &Path, project: &Path) -> Result<()> {
    let mut command = Command::new(exe);
    command
        .arg("--root")
        .arg(project)
        .args(["lsp", "serve"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A new session keeps the broker alive when the hook or MCP server that started it exits.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("lsp-broker-spawn: cannot run {}", exe.display()))?;
    // Reap the launcher's child so it does not linger as a zombie of this process.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Starts the project's broker unless one answers; waits up to `wait` for it.
pub fn ensure_broker(home: &Path, project: &Path, exe: &Path, wait: Duration) -> Result<Broker> {
    let files = BrokerFiles::new(home, project)?;
    let ping = json!({"op": "ping"});
    if send(&files.socket, &ping, Duration::from_secs(5)).is_ok() {
        return Ok(Broker::Running);
    }
    spawn_broker(exe, project)?;
    let start = Instant::now();
    while start.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(100));
        if send(&files.socket, &ping, Duration::from_secs(5)).is_ok() {
            return Ok(Broker::Started);
        }
    }
    Ok(Broker::Starting)
}

fn harness_exe() -> Result<PathBuf> {
    std::env::current_exe().context("cannot locate the harness executable")
}

/// Runs one language-server tool for an MCP call or `harness lsp query`.
pub fn query(project: &Path, tool: &str, args: Value) -> Result<Value> {
    crate::session_start::ensure_ready(project)?;
    require_places(project)?;
    let home = dirs::home_dir().ok_or_else(|| anyhow!("home folder is unavailable"))?;
    let files = BrokerFiles::new(&home, project)?;
    let request = json!({"op": "query", "tool": tool, "args": args});
    let timeout = Duration::from_secs(300);
    match send(&files.socket, &request, timeout) {
        Err(error) if error.to_string().starts_with("lsp-broker-unreachable") => {
            match ensure_broker(&home, project, &harness_exe()?, Duration::from_secs(20))? {
                Broker::Starting => bail!(
                    "lsp-broker-starting: the language-server broker did not answer within 20 s; retry"
                ),
                _ => send(&files.socket, &request, timeout),
            }
        }
        other => other,
    }
}

/// The session key for baselines: the agent host's thread or session id, else `session`.
pub fn session_key() -> String {
    ["CODEX_THREAD_ID", "CLAUDE_CODE_SESSION_ID"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "session".into())
}

/// Asks the broker to hold a baseline of `place` (or every place) under `key`, starting the
/// broker when needed. The baseline lives only in the broker's memory.
pub fn snapshot(project: &Path, key: &str, place: Option<&str>) -> Result<Value> {
    request(project, json!({"op": "snapshot", "key": key, "place": place}))
}

/// Compares `place`'s scripts in Studio now with the baseline held under `key`.
pub fn changes(project: &Path, key: &str, place: Option<&str>) -> Result<Value> {
    request(project, json!({"op": "changes", "key": key, "place": place}))
}

/// Rule findings run inside the broker over its cached copy of a place. `args` holds `place`,
/// `paths` in any instance-path form, `families`, optional `baseline_keys` and `loose_dots`;
/// the reply lists `resolved` and `missing`, and with a baseline held under one of the keys
/// marks each finding `new`. Only findings cross the socket.
pub fn rules(project: &Path, args: Value) -> Result<Value> {
    let mut request = args;
    request["op"] = json!("rules");
    self::request(project, request)
}

/// Resolves instance-path specs against `place`'s scripts and their ancestors.
pub fn resolve(project: &Path, place: &str, paths: &[String]) -> Result<Value> {
    request(project, json!({"op": "resolve", "place": place, "paths": paths}))
}

/// Refuses before any broker starts when AGENTS.md maps no place.
fn require_places(project: &Path) -> Result<()> {
    let places = crate::studio::read_places_block(&project.join("AGENTS.md")).unwrap_or_default();
    if places.is_empty() {
        bail!("no-places: AGENTS.md has no `## places` block; map places with `harness studio map <Name>`")
    }
    Ok(())
}

fn request(project: &Path, request: Value) -> Result<Value> {
    require_places(project)?;
    let home = dirs::home_dir().ok_or_else(|| anyhow!("home folder is unavailable"))?;
    let files = BrokerFiles::new(&home, project)?;
    let timeout = Duration::from_secs(300);
    match send(&files.socket, &request, timeout) {
        Err(error) if error.to_string().starts_with("lsp-broker-unreachable") => {
            crate::session_start::ensure_ready(project)?;
            match ensure_broker(&home, project, &harness_exe()?, Duration::from_secs(20))? {
                Broker::Starting => bail!(
                    "lsp-broker-starting: the language-server broker did not answer within 20 s; retry"
                ),
                _ => send(&files.socket, &request, timeout),
            }
        }
        other => other,
    }
}

/// Holds an `attach` connection for the life of an MCP server so the broker outlives no
/// session by more than its idle time. Reconnects after the broker restarts.
pub fn attach_in_background(project: PathBuf) {
    std::thread::spawn(move || {
        let Some(home) = dirs::home_dir() else { return };
        let Ok(files) = BrokerFiles::new(&home, &project) else {
            return;
        };
        let Ok(exe) = harness_exe() else { return };
        loop {
            if ensure_broker(&home, &project, &exe, Duration::from_secs(10)).is_ok() {
                if let Ok(mut stream) = UnixStream::connect(&files.socket) {
                    if writeln!(stream, "{}", json!({"op": "attach"})).is_ok() {
                        let mut sink = String::new();
                        let mut reader = BufReader::new(&stream);
                        // Blocks until the broker exits.
                        while reader.read_line(&mut sink).is_ok_and(|n| n > 0) {
                            sink.clear();
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

/// One status line per place in setup format, for session start and `harness lsp status`.
pub fn place_lines(home: &Path, project: &Path) -> Vec<String> {
    let places = match crate::studio::read_places_block(&project.join("AGENTS.md")) {
        Ok(places) => places,
        Err(error) => {
            return vec![format!(
                "lsp|WARN|cannot read the AGENTS.md places block: {error:#}"
            )]
        }
    };
    let status = BrokerFiles::new(home, project)
        .ok()
        .and_then(|f| send(&f.socket, &json!({"op": "status"}), Duration::from_secs(5)).ok());
    places
        .iter()
        .map(|(name, id)| {
            let port = port(*id);
            let entry = status.as_ref().and_then(|s| {
                s["places"]
                    .as_array()?
                    .iter()
                    .find(|p| p["name"].as_str() == Some(name))
                    .cloned()
            });
            if let Some(error) = entry.as_ref().and_then(|e| e["error"].as_str()) {
                return format!("lsp:{name}|BLOCKED|127.0.0.1:{port}|{error}");
            }
            match probe_info(port, Duration::from_millis(500)) {
                Some(info) if info["placeId"].as_u64() == Some(*id) => format!(
                    "lsp:{name}|LISTENING|127.0.0.1:{port}|plugin:{}",
                    if info["owned"] == true { "connected" } else { "waiting" }
                ),
                Some(info) => format!(
                    "lsp:{name}|BLOCKED|127.0.0.1:{port}|port-held: the port answers for PlaceId {}",
                    info["placeId"]
                ),
                None if status.is_none() => {
                    format!("lsp:{name}|STARTING|127.0.0.1:{port}|the broker is not answering yet")
                }
                None => format!("lsp:{name}|STARTING|127.0.0.1:{port}|the server is starting"),
            }
        })
        .collect()
}

/// Category of a script in the standard Studio layout, from its instance path.
fn layout_category(path: &str) -> Option<&'static str> {
    let parts: Vec<&str> = path.split('/').collect();
    let has = |name: &str| parts.iter().any(|p| *p == name);
    if has("Services") || has("PlaceServices") {
        Some("services")
    } else if has("Controllers") || has("PlaceControllers") {
        Some("controllers")
    } else if parts.first() == Some(&"ReplicatedStorage") && !has("_Index") {
        Some("modules")
    } else if parts.first() == Some(&"ServerScriptService") && parts.get(1) == Some(&"Modules") {
        Some("modules")
    } else {
        None
    }
}

/// `project_inspect`'s Studio section for one place: services, controllers and modules from
/// the open place, each with the top-level symbols the language server reports. Never fails;
/// an unreachable place returns its status and the reason.
pub fn studio_layout(project: &Path, place: &str) -> Value {
    let args = json!({"place": place, "kind": "workspace", "query": "", "limit": 500,
                      "script_lines": true});
    let result = match query(project, "symbols", args) {
        Ok(result) => result,
        Err(error) => {
            let text = format!("{error:#}");
            let status = text.split(':').next().unwrap_or("unavailable").to_string();
            return json!({"place": place, "status": status, "error": text});
        }
    };
    let mut groups: std::collections::BTreeMap<&str, std::collections::BTreeMap<String, Vec<Value>>> =
        Default::default();
    let mut lines = std::collections::BTreeMap::new();
    for script in result["scripts"].as_array().into_iter().flatten() {
        let Some(path) = script["path"].as_str() else {
            continue;
        };
        lines.insert(path.to_string(), script["lines"].clone());
        if let Some(category) = layout_category(path) {
            groups.entry(category).or_default().entry(path.to_string()).or_default();
        }
    }
    for row in result["items"].as_array().into_iter().flatten() {
        let Some(path) = row["path"].as_str() else {
            continue;
        };
        let Some(category) = layout_category(path) else {
            continue;
        };
        let symbols = groups.entry(category).or_default().entry(path.to_string()).or_default();
        let top = row["container"].as_str().is_none_or(|c| {
            path.rsplit('/').next() == Some(c) || c.is_empty()
        });
        if top && symbols.len() < 20 {
            symbols.push(json!({"name": row["name"], "kind": row["kind"], "line": row["line"]}));
        }
    }
    let mut out = json!({"place": place, "status": "connected", "plugin": result["plugin"],
                         "truncated": result["truncated"]});
    for category in ["services", "controllers", "modules"] {
        let rows: Vec<Value> = groups
            .remove(category)
            .unwrap_or_default()
            .into_iter()
            .map(|(path, symbols)| {
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                let lines = lines.get(&path).cloned().unwrap_or(Value::Null);
                json!({"name": name, "path": path, "lines": lines, "symbols": symbols})
            })
            .collect();
        out[category] = json!(rows);
    }
    out
}

const USAGE: &str = "usage: harness [--root PROJECT] lsp <serve [--idle-seconds N] [--studio-cmd CMD] | status | stop | query <tool> [--args JSON]>";

/// `harness lsp …`.
pub fn run(project: &Path, args: &[OsString]) -> Result<i32> {
    let words: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let home = dirs::home_dir().ok_or_else(|| anyhow!("home folder is unavailable"))?;
    match words.first().map(String::as_str) {
        None | Some("--help" | "-h") => {
            println!("{USAGE}\n\nTools for query: diagnostics, symbols, navigate, inspect, edit. --args takes the MCP tool's JSON input.");
            Ok(0)
        }
        Some("serve") => {
            let mut idle = IDLE;
            let mut studio_cmd = None;
            let mut rest = words[1..].iter();
            while let Some(word) = rest.next() {
                match word.as_str() {
                    "--idle-seconds" => {
                        idle = Duration::from_secs(
                            rest.next()
                                .and_then(|v| v.parse().ok())
                                .ok_or_else(|| anyhow!("--idle-seconds needs a number"))?,
                        )
                    }
                    "--studio-cmd" => {
                        studio_cmd = Some(
                            rest.next()
                                .ok_or_else(|| anyhow!("--studio-cmd needs a command"))?
                                .clone(),
                        )
                    }
                    other => bail!("unrecognized argument: {other}\n{USAGE}"),
                }
            }
            broker::serve(broker::Options {
                project: project.to_path_buf(),
                home,
                idle,
                studio_cmd,
            })
        }
        Some("status") => {
            for line in place_lines(&home, project) {
                println!("{line}");
            }
            Ok(0)
        }
        Some("stop") => {
            let files = BrokerFiles::new(&home, project)?;
            match send(
                &files.socket,
                &json!({"op": "stop"}),
                Duration::from_secs(10),
            ) {
                Ok(_) => println!("lsp|STOPPED"),
                Err(_) => println!("lsp|NOT-RUNNING"),
            }
            Ok(0)
        }
        Some("query") => {
            let tool = words
                .get(1)
                .ok_or_else(|| anyhow!("query needs a tool\n{USAGE}"))?;
            let args = match words.get(2).map(String::as_str) {
                Some("--args") => {
                    serde_json::from_str(words.get(3).ok_or_else(|| anyhow!("--args needs JSON"))?)?
                }
                None => json!({}),
                Some(other) => bail!("unrecognized argument: {other}\n{USAGE}"),
            };
            match query(project, tool, args) {
                Ok(result) => {
                    println!("{}", serde_json::to_string_pretty(&result)?);
                    Ok(0)
                }
                Err(error) => {
                    eprintln!("{error:#}");
                    Ok(2)
                }
            }
        }
        Some(other) => bail!("unknown lsp command {other}\n{USAGE}"),
    }
}
