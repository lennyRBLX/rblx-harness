//! `studio session`, `studio wait`, `studio sessions` and `studio window`: multi-client test
//! sessions started from an Edit Studio, attribute waits in a test datamodel, Studio test
//! processes addressed by pid, and Studio windows checked by title. Every Studio call is short;
//! the launch and EndTest run in spawned threads inside Studio.
use crate::studio_link::{check_writable, decode_reply, luau_request, StudioRpc};
use anyhow::{anyhow, bail, ensure, Result};
use clap::Parser;
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};

const SESSION_LUAU: &str = include_str!("studio_link/session.luau");
/// Seconds a Studio connector call may take; each call stays well under 40.
const CALL_SECONDS: u64 = 30;
const POLL: Duration = Duration::from_millis(250);

fn print(value: Value) {
    println!("{value}");
}

/// Prints `{"status": status, ...}` and returns exit code 2.
fn refuse(status: &str, detail: Value) -> i32 {
    let mut out = json!({"status": status});
    if let Value::Object(extra) = detail {
        out.as_object_mut().unwrap().extend(extra);
    }
    print(out);
    2
}

/// Turns Studio transport and selection errors into `unavailable` (exit 3).
fn environment(result: Result<i32>) -> Result<i32> {
    match result {
        Ok(code) => Ok(code),
        Err(e) => {
            let text = format!("{e:#}");
            let cause = text.split_once(": ").map_or("", |(c, _)| c);
            if cause.starts_with("studiomcp") || cause == "no-studio" || cause == "unknown-studio" {
                print(json!({"status": "unavailable", "cause": cause, "detail": text}));
                return Ok(3);
            }
            Err(e)
        }
    }
}

fn connect(mcp_cmd: Option<&str>) -> Result<StudioRpc> {
    StudioRpc::new(mcp_cmd, CALL_SECONDS)
}

/// Runs one session op in `datamodel` of `studio_id`.
fn op(rpc: &mut StudioRpc, studio_id: &str, datamodel: &str, request: Value) -> Result<Value> {
    let code = luau_request(SESSION_LUAU, &request);
    let text = rpc.call(
        "execute_luau",
        json!({"code": code, "datamodel_type": datamodel}),
        Some(studio_id),
    )?;
    decode_reply(&text)
}

fn studio_ids(rpc: &mut StudioRpc) -> Result<Vec<String>> {
    Ok(rpc
        .list_studios()?
        .iter()
        .filter_map(|s| s["id"].as_str().map(str::to_string))
        .collect())
}

/// The datamodel a test window shows: `Server` or `Client`, from `get_studio_state`.
fn focused_datamodel(rpc: &mut StudioRpc, studio_id: &str) -> Option<String> {
    let text = rpc.call("get_studio_state", json!({}), Some(studio_id)).ok()?;
    let re = Regex::new(r"Focused DataModel[^:\n]*:\s*(Server|Client)").unwrap();
    re.captures(&text).map(|c| c[1].to_string())
}

/// Accepts a JSON array of instance names or an escaped `/`-joined path.
pub(crate) fn instance_path(text: &str) -> Result<String> {
    let text = text.trim();
    let path = if text.starts_with('[') {
        let names: Vec<String> = serde_json::from_str(text)
            .map_err(|_| anyhow!("--path JSON must be an array of instance names"))?;
        names
            .iter()
            .map(|n| crate::studio_write::escape_segment(n))
            .collect::<Vec<_>>()
            .join("/")
    } else {
        text.strip_prefix("game/").unwrap_or(text).to_string()
    };
    ensure!(
        !path.is_empty() && path.split('/').all(|s| !s.is_empty()),
        "--path needs nonempty instance names"
    );
    Ok(path)
}

// ---------------------------------------------------------------------------------------------
// Session record: instance paths, flags and Studio ids only, under .harness/sessions/.

fn record_path(studio_id: &str) -> PathBuf {
    let safe: String = studio_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    PathBuf::from(".harness/sessions").join(format!("{safe}.json"))
}

fn read_record(studio_id: &str) -> Option<Value> {
    serde_json::from_slice(&fs::read(record_path(studio_id)).ok()?).ok()
}

fn write_record(studio_id: &str, record: &Value) -> Result<()> {
    let path = record_path(studio_id);
    fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension("tmp");
    fs::write(&temp, serde_json::to_vec_pretty(record)?)?;
    fs::rename(temp, path)?;
    Ok(())
}

fn remove_record(studio_id: &str) {
    let _ = fs::remove_file(record_path(studio_id));
}

fn flag_list(record: &Value) -> Vec<Value> {
    record["flags"].as_array().cloned().unwrap_or_default()
}

/// Restores the recorded Enabled flags in Edit.
fn restore_flags(rpc: &mut StudioRpc, studio_id: &str, record: &Value) -> Result<usize> {
    let flags = flag_list(record);
    if flags.is_empty() {
        return Ok(0);
    }
    rpc.ensure_writable(Some(studio_id))?;
    let reply = op(rpc, studio_id, "Edit", json!({"op": "flags", "set": flags}))?;
    ensure!(
        reply["status"] == "set",
        "flags-not-restored: {} {}",
        reply["reason"].as_str().unwrap_or("unknown"),
        reply["path"].as_str().unwrap_or("")
    );
    Ok(flags.len())
}

// ---------------------------------------------------------------------------------------------
// Processes

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudioProcess {
    pub pid: u32,
    pub etime: String,
    /// `edit`, `server`, `client` or `other`.
    pub role: String,
    pub editpid: Option<u32>,
    pub place_id: Option<u64>,
}

/// Studio processes in `ps -axo pid=,etime=,command=` output. StudioMCP and crash handlers
/// are left out.
pub fn parse_ps(text: &str) -> Vec<StudioProcess> {
    let editpid = Regex::new(r"-editpid\s+(\d+)").unwrap();
    let place = Regex::new(r#"(?i)placeId"?[:=\s]+(\d+)"#).unwrap();
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(pid), Some(etime)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Ok(pid) = pid.parse::<u32>() else {
            continue;
        };
        let command = parts.collect::<Vec<_>>().join(" ");
        let program = command.split(" -").next().unwrap_or("");
        if !program.contains("RobloxStudio")
            || program.contains("StudioMCP")
            || program.contains("CrashHandler")
        {
            continue;
        }
        let role = if command.contains("-task StartServer") {
            "server"
        } else if command.contains("-task StartClient") {
            "client"
        } else if command.contains("EditPlace") || command.contains("launchmode:edit") {
            "edit"
        } else {
            "other"
        };
        out.push(StudioProcess {
            pid,
            etime: etime.to_string(),
            role: role.to_string(),
            editpid: editpid.captures(&command).and_then(|c| c[1].parse().ok()),
            place_id: place.captures(&command).and_then(|c| c[1].parse().ok()),
        });
    }
    out
}

/// Lists processes and sends signals: the system's `ps` and `kill`, or `--ps-cmd` and
/// `--kill-cmd` (run as `<cmd> <TERM|KILL> <pid>`) when given.
pub struct ProcessControl {
    ps_cmd: Option<Vec<String>>,
    kill_cmd: Option<Vec<String>>,
}

impl ProcessControl {
    pub fn new(ps_cmd: Option<&str>, kill_cmd: Option<&str>) -> Result<Self> {
        let split = |c: Option<&str>| -> Result<Option<Vec<String>>> {
            Ok(match c {
                Some(c) => {
                    let argv = shell_words::split(c)?;
                    ensure!(!argv.is_empty(), "empty process command");
                    Some(argv)
                }
                None => None,
            })
        };
        Ok(Self {
            ps_cmd: split(ps_cmd)?,
            kill_cmd: split(kill_cmd)?,
        })
    }

    pub fn list(&self) -> Result<Vec<StudioProcess>> {
        let output = match &self.ps_cmd {
            Some(argv) => Command::new(&argv[0]).args(&argv[1..]).output()?,
            None => Command::new("ps").args(["-axo", "pid=,etime=,command="]).output()?,
        };
        ensure!(output.status.success(), "ps-failed: the process listing failed");
        Ok(parse_ps(&String::from_utf8_lossy(&output.stdout)))
    }

    fn signal(&self, pid: u32, kill: bool) -> Result<()> {
        match &self.kill_cmd {
            Some(argv) => {
                let status = Command::new(&argv[0])
                    .args(&argv[1..])
                    .arg(if kill { "KILL" } else { "TERM" })
                    .arg(pid.to_string())
                    .status()?;
                ensure!(status.success(), "kill-failed: {pid}");
            }
            None => {
                let sig = if kill { libc::SIGKILL } else { libc::SIGTERM };
                // A process that already exited is fine.
                unsafe { libc::kill(pid as i32, sig) };
            }
        }
        Ok(())
    }

    /// Stops the test server and clients that `editpid` launched; never the Edit process.
    /// Returns the pids ended and those still running.
    pub fn end_tests(&self, editpid: u32, grace: Duration) -> Result<(Vec<u32>, Vec<u32>)> {
        let listed = self.list()?;
        let edit = listed.iter().find(|p| p.pid == editpid);
        ensure!(
            edit.is_some_and(|p| p.role == "edit"),
            "not-edit: {editpid} is not a Studio Edit process; list them with `harness studio sessions`"
        );
        let targets: Vec<u32> = listed
            .iter()
            .filter(|p| {
                p.editpid == Some(editpid)
                    && p.pid != editpid
                    && matches!(p.role.as_str(), "server" | "client")
            })
            .map(|p| p.pid)
            .collect();
        for pid in &targets {
            self.signal(*pid, false)?;
        }
        let alive = |this: &Self| -> Result<Vec<u32>> {
            let now: BTreeSet<u32> = this.list()?.iter().map(|p| p.pid).collect();
            Ok(targets.iter().copied().filter(|p| now.contains(p)).collect())
        };
        let deadline = Instant::now() + grace;
        let mut left = alive(self)?;
        while !left.is_empty() && Instant::now() < deadline {
            std::thread::sleep(POLL);
            left = alive(self)?;
        }
        for pid in &left {
            self.signal(*pid, true)?;
        }
        if !left.is_empty() {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !left.is_empty() && Instant::now() < deadline {
                std::thread::sleep(POLL);
                left = alive(self)?;
            }
        }
        let ended = targets.iter().copied().filter(|p| !left.contains(p)).collect();
        Ok((ended, left))
    }
}

#[derive(Parser)]
#[command(name = "studio sessions")]
struct SessionsArgs {
    /// Edit process whose test server and clients to stop.
    #[arg(long)]
    end: Option<u32>,
    #[arg(long, hide = true)]
    ps_cmd: Option<String>,
    #[arg(long, hide = true)]
    kill_cmd: Option<String>,
}

fn process_json(p: &StudioProcess) -> Value {
    json!({"pid": p.pid, "role": p.role, "editpid": p.editpid, "place_id": p.place_id, "etime": p.etime})
}

fn sessions(a: SessionsArgs) -> Result<i32> {
    let control = ProcessControl::new(a.ps_cmd.as_deref(), a.kill_cmd.as_deref())?;
    if let Some(editpid) = a.end {
        return match control.end_tests(editpid, Duration::from_secs(10)) {
            Ok((ended, left)) => {
                let code = if left.is_empty() { 0 } else { 2 };
                print(json!({"status": if left.is_empty() {"ended"} else {"still-running"},
                             "editpid": editpid, "ended": ended, "running": left}));
                Ok(code)
            }
            Err(e) => Ok(refuse("refused", json!({"detail": format!("{e:#}")}))),
        };
    }
    let listed = control.list()?;
    print(json!({"status": "listed", "processes": listed.iter().map(process_json).collect::<Vec<_>>()}));
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// Windows

/// Reads window titles of a process and resizes one window. The default uses System Events
/// through `osascript` (macOS); `--window-cmd` replaces it as `<cmd> titles <pid>` (one title
/// per line) and `<cmd> resize <pid> <index> <title> <w> <h>` (prints `WxH`).
pub struct WindowControl {
    cmd: Option<Vec<String>>,
}

fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

impl WindowControl {
    pub fn new(cmd: Option<&str>) -> Result<Self> {
        Ok(Self {
            cmd: cmd.map(shell_words::split).transpose()?,
        })
    }

    fn run(&self, args: &[String], script: &str) -> Result<String> {
        let output = match &self.cmd {
            Some(argv) => Command::new(&argv[0]).args(&argv[1..]).args(args).output()?,
            None => {
                ensure!(cfg!(target_os = "macos"), "window-unsupported: window control needs macOS");
                Command::new("osascript").arg("-e").arg(script).output()?
            }
        };
        ensure!(
            output.status.success(),
            "window-failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    pub fn titles(&self, pid: u32) -> Result<Vec<String>> {
        // Address the process inside `tell`; a stored process reference can resolve to another
        // Studio process.
        let script = format!(
            "tell application \"System Events\"\n tell (first application process whose unix id is {pid})\n  set out to \"\"\n  repeat with w in windows\n   set out to out & (name of w) & linefeed\n  end repeat\n  return out\n end tell\nend tell"
        );
        Ok(self
            .run(&["titles".into(), pid.to_string()], &script)?
            .lines()
            .map(str::to_string)
            .filter(|t| !t.is_empty())
            .collect())
    }

    pub fn resize(&self, pid: u32, index: usize, title: &str, w: u32, h: u32) -> Result<String> {
        let script = format!(
            "tell application \"System Events\"\n tell (first application process whose unix id is {pid})\n  set w to window {index}\n  if name of w is not {} then error \"title-changed\"\n  set size of w to {{{w}, {h}}}\n  set s to size of w\n  return ((item 1 of s) as text) & \"x\" & ((item 2 of s) as text)\n end tell\nend tell",
            applescript_string(title)
        );
        let args = [
            "resize".to_string(),
            pid.to_string(),
            index.to_string(),
            title.to_string(),
            w.to_string(),
            h.to_string(),
        ];
        Ok(self.run(&args, &script)?.trim().to_string())
    }
}

#[derive(Parser)]
#[command(name = "studio window")]
struct WindowArgs {
    #[arg(long)]
    pid: u32,
    /// The exact title the window must have, such as `Place1 - Roblox Studio`.
    #[arg(long)]
    expect_title: String,
    /// New size as `<width>x<height>`.
    #[arg(long)]
    size: String,
    #[arg(long, hide = true)]
    ps_cmd: Option<String>,
    #[arg(long, hide = true)]
    window_cmd: Option<String>,
}

fn parse_size(text: &str) -> Result<(u32, u32)> {
    let (w, h) = text
        .split_once(['x', 'X'])
        .ok_or_else(|| anyhow!("--size takes <width>x<height>"))?;
    let (w, h) = (w.trim().parse::<u32>()?, h.trim().parse::<u32>()?);
    ensure!(
        (200..=8192).contains(&w) && (200..=8192).contains(&h),
        "--size must be 200 to 8192 pixels on each side"
    );
    Ok((w, h))
}

fn window(a: WindowArgs) -> Result<i32> {
    let (w, h) = parse_size(&a.size)?;
    let processes = ProcessControl::new(a.ps_cmd.as_deref(), None)?.list()?;
    let Some(process) = processes.iter().find(|p| p.pid == a.pid) else {
        return Ok(refuse("refused", json!({"cause": "not-studio", "pid": a.pid,
            "detail": "the pid is not a running Studio process; list them with `harness studio sessions`"})));
    };
    let control = WindowControl::new(a.window_cmd.as_deref())?;
    let titles = control.titles(a.pid)?;
    let matching: Vec<usize> = titles
        .iter()
        .enumerate()
        .filter(|(_, t)| **t == a.expect_title)
        .map(|(i, _)| i + 1)
        .collect();
    let index = match matching.as_slice() {
        [one] => *one,
        [] => {
            return Ok(refuse("refused", json!({"cause": "title-mismatch", "pid": a.pid,
                "expected": a.expect_title, "titles": titles})))
        }
        _ => {
            return Ok(refuse("refused", json!({"cause": "ambiguous-window", "pid": a.pid,
                "expected": a.expect_title, "count": matching.len()})))
        }
    };
    let size = control.resize(a.pid, index, &a.expect_title, w, h)?;
    print(json!({"status": "resized", "pid": a.pid, "role": process.role,
                 "title": a.expect_title, "size": size, "requested": format!("{w}x{h}")}));
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// Session start, keepalive and end

#[derive(Parser)]
#[command(name = "studio session start")]
struct StartArgs {
    #[arg(long)]
    studio_id: String,
    /// Test clients, 1 to 8.
    #[arg(long)]
    clients: u32,
    /// The LIVE pair to enable, as `LIVE.<Name>` or `<Name>`. Give exactly one.
    #[arg(long)]
    enable: Vec<String>,
    /// Test arguments as a JSON object; `SkipReview` is always true.
    #[arg(long)]
    args: Option<String>,
    /// Seconds to wait for every player before a start counts as hung.
    #[arg(long, default_value_t = 90)]
    timeout: u64,
    /// Seconds to wait after a hung test closes before the one relaunch.
    #[arg(long, default_value_t = 20)]
    settle: u64,
    /// The Edit process pid, when the process list cannot tell it.
    #[arg(long)]
    edit_pid: Option<u32>,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
    #[arg(long, hide = true)]
    ps_cmd: Option<String>,
    #[arg(long, hide = true)]
    kill_cmd: Option<String>,
}

#[derive(Parser)]
#[command(name = "studio session keepalive")]
struct KeepaliveArgs {
    #[arg(long)]
    studio_id: String,
    /// Seconds to keep going; 0 runs one round.
    #[arg(long = "for", default_value_t = 0)]
    duration: u64,
    /// Seconds between rounds, 10 to 15.
    #[arg(long, default_value_t = 12)]
    interval: u64,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

#[derive(Parser)]
#[command(name = "studio session end")]
struct EndArgs {
    #[arg(long)]
    studio_id: String,
    /// Seconds to wait for the test windows to close.
    #[arg(long, default_value_t = 30)]
    timeout: u64,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

fn live_name(name: &str) -> String {
    if name.starts_with("LIVE.") {
        name.to_string()
    } else {
        format!("LIVE.{name}")
    }
}

fn is_client_half(script: &Value) -> bool {
    script["class"] == "LocalScript" || script["run_context"] == "Client"
}

enum Launch {
    Ready { server: String, clients: Vec<String> },
    Hung { reason: String, server: Option<String>, windows: Vec<String> },
    Failed(String),
}

/// Launches the test and waits for a server window and `clients` client windows with every
/// player joined.
fn launch(rpc: &mut StudioRpc, a: &StartArgs, args: &Value) -> Result<Launch> {
    let before: BTreeSet<String> = studio_ids(rpc)?.into_iter().collect();
    let reply = op(rpc, &a.studio_id, "Edit", json!({"op": "launch", "clients": a.clients, "args": args}))?;
    if reply["status"] != "launching" {
        return Ok(Launch::Failed(reply["reason"].as_str().unwrap_or("launch refused").into()));
    }
    let deadline = Instant::now() + Duration::from_secs(a.timeout);
    let mut roles: BTreeMap<String, String> = BTreeMap::new();
    let mut windows = Vec::new();
    loop {
        let status = op(rpc, &a.studio_id, "Edit", json!({"op": "launch_status"}))?;
        let launch = status["launch"].as_str().unwrap_or("");
        if let Some(error) = launch.strip_prefix("error ") {
            if error.contains("still in progress") {
                return Ok(Launch::Hung { reason: error.into(), server: None, windows });
            }
            return Ok(Launch::Failed(error.into()));
        }
        if launch.starts_with("done") {
            return Ok(Launch::Failed(format!("the test ended before every player joined: {launch}")));
        }
        windows = studio_ids(rpc)?
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        for id in &windows {
            if !roles.contains_key(id) {
                if let Some(role) = focused_datamodel(rpc, id) {
                    roles.insert(id.clone(), role);
                }
            }
        }
        roles.retain(|id, _| windows.contains(id));
        let server = roles.iter().find(|(_, r)| *r == "Server").map(|(id, _)| id.clone());
        let clients: Vec<String> = roles
            .iter()
            .filter(|(_, r)| *r == "Client")
            .map(|(id, _)| id.clone())
            .collect();
        if let Some(server) = &server {
            if clients.len() >= a.clients as usize {
                if let Ok(players) = op(rpc, server, "Server", json!({"op": "players"})) {
                    if players["players"].as_u64().unwrap_or(0) >= a.clients as u64 {
                        return Ok(Launch::Ready { server: server.clone(), clients });
                    }
                }
            }
        }
        if Instant::now() >= deadline {
            return Ok(Launch::Hung {
                reason: format!(
                    "after {} s: server={} clients={}/{}",
                    a.timeout,
                    server.is_some(),
                    clients.len(),
                    a.clients
                ),
                server,
                windows,
            });
        }
        std::thread::sleep(POLL);
    }
}

/// The Edit process pid: `--edit-pid`, else the one Edit process of this place, else the one
/// Edit pid the test processes name.
fn edit_pid(control: &ProcessControl, given: Option<u32>, place_id: u64) -> Option<u32> {
    if given.is_some() {
        return given;
    }
    let listed = control.list().ok()?;
    let edits: Vec<u32> = listed
        .iter()
        .filter(|p| p.role == "edit" && p.place_id == Some(place_id))
        .map(|p| p.pid)
        .collect();
    if let [one] = edits.as_slice() {
        return Some(*one);
    }
    let named: BTreeSet<u32> = listed
        .iter()
        .filter(|p| matches!(p.role.as_str(), "server" | "client"))
        .filter_map(|p| p.editpid)
        .collect();
    (named.len() == 1).then(|| *named.iter().next().unwrap())
}

/// Waits until none of `windows` is in the Studio list.
fn wait_closed(rpc: &mut StudioRpc, windows: &[String], seconds: u64) -> Result<Vec<String>> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let now: BTreeSet<String> = studio_ids(rpc)?.into_iter().collect();
        let open: Vec<String> = windows.iter().filter(|w| now.contains(*w)).cloned().collect();
        if open.is_empty() || Instant::now() >= deadline {
            return Ok(open);
        }
        std::thread::sleep(POLL);
    }
}

fn start(a: StartArgs) -> Result<i32> {
    if a.enable.len() != 1 {
        return Ok(refuse("refused", json!({"cause": "one-live-pair",
            "detail": "enable exactly one LIVE pair per session", "enable": a.enable})));
    }
    ensure!((1..=8).contains(&a.clients), "--clients must be 1 to 8");
    let mut args = match &a.args {
        Some(text) => serde_json::from_str::<Value>(text)?,
        None => json!({}),
    };
    ensure!(args.is_object(), "--args must be a JSON object");
    args["SkipReview"] = json!(true);
    if let Some(record) = read_record(&a.studio_id) {
        return Ok(refuse("refused", json!({"cause": "session-active", "live": record["live"],
            "detail": "end the running session with `harness studio session end` first"})));
    }
    let control = ProcessControl::new(a.ps_cmd.as_deref(), a.kill_cmd.as_deref())?;
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let studios = rpc.list_studios()?;
    let entry = studios
        .iter()
        .find(|s| s["id"] == a.studio_id.as_str())
        .ok_or_else(|| anyhow!("unknown-studio: {} is not in the Studio list", a.studio_id))?;
    check_writable(entry)?;
    let place_id = entry["place_id"].as_u64().unwrap_or(0);

    let wanted = live_name(&a.enable[0]);
    let live = op(&mut rpc, &a.studio_id, "Edit", json!({"op": "live"}))?;
    if live["running"] == true {
        return Ok(refuse("refused", json!({"cause": "not-edit", "detail": "stop the playtest first"})));
    }
    let scripts = live["scripts"].as_array().cloned().unwrap_or_default();
    let pair: Vec<&Value> = scripts.iter().filter(|s| s["name"] == wanted.as_str()).collect();
    let servers = pair.iter().filter(|s| !is_client_half(s)).count();
    let clients = pair.len() - servers;
    if servers != 1 || clients > 1 {
        return Ok(refuse("refused", json!({"cause": if pair.is_empty() {"missing"} else {"ambiguous"},
            "live": wanted, "servers": servers, "clients": clients,
            "detail": "a LIVE pair is one server Script and at most one client script with the same name"})));
    }
    // Enable the pair, disable every other enabled LIVE script, and record the originals.
    let mut set = Vec::new();
    let mut flags = Vec::new();
    for script in &scripts {
        let want = script["name"] == wanted.as_str();
        if script["enabled"].as_bool() != Some(want) {
            set.push(json!({"path": script["path"], "enabled": want}));
            flags.push(json!({"path": script["path"], "enabled": script["enabled"]}));
        }
    }
    let mut record = json!({"studio_id": a.studio_id, "live": wanted, "clients": a.clients,
                            "flags": flags, "server": null, "client_ids": []});
    write_record(&a.studio_id, &record)?;
    let outcome = (|| -> Result<i32> {
        if !set.is_empty() {
            rpc.ensure_writable(Some(&a.studio_id))?;
            let reply = op(&mut rpc, &a.studio_id, "Edit", json!({"op": "flags", "set": set}))?;
            if reply["status"] != "set" {
                remove_record(&a.studio_id);
                return Ok(refuse("refused", json!({"cause": "flags", "reply": reply})));
            }
        }
        let mut attempts = Vec::new();
        for attempt in 1..=2 {
            match launch(&mut rpc, &a, &args)? {
                Launch::Ready { server, clients } => {
                    record["server"] = json!(server);
                    record["client_ids"] = json!(clients);
                    write_record(&a.studio_id, &record)?;
                    print(json!({"status": "running", "live": wanted, "server": server,
                                 "clients": clients, "attempt": attempt, "hung": attempts}));
                    return Ok(0);
                }
                Launch::Failed(reason) => {
                    restore_flags(&mut rpc, &a.studio_id, &record)?;
                    remove_record(&a.studio_id);
                    return Ok(refuse("failed", json!({"reason": reason, "hung": attempts})));
                }
                Launch::Hung { reason, server, windows } => {
                    attempts.push(json!(reason));
                    if let Some(server) = &server {
                        let _ = op(&mut rpc, server, "Server", json!({"op": "end", "reason": "harness-hung-start"}));
                    }
                    let editpid = edit_pid(&control, a.edit_pid, place_id);
                    if let Some(editpid) = editpid {
                        control.end_tests(editpid, Duration::from_secs(10))?;
                    }
                    let open = wait_closed(&mut rpc, &windows, 30)?;
                    if attempt == 2 || !open.is_empty() {
                        restore_flags(&mut rpc, &a.studio_id, &record)?;
                        remove_record(&a.studio_id);
                        return Ok(refuse("hung", json!({"attempts": attempts, "open": open,
                            "editpid": editpid,
                            "detail": "end the test processes with `harness studio sessions --end <editpid>`, wait 20 s, then start again"})));
                    }
                    std::thread::sleep(Duration::from_secs(a.settle));
                }
            }
        }
        unreachable!()
    })();
    if outcome.is_err() {
        let _ = restore_flags(&mut rpc, &a.studio_id, &record);
        remove_record(&a.studio_id);
    }
    outcome
}

fn keepalive(a: KeepaliveArgs) -> Result<i32> {
    let Some(record) = read_record(&a.studio_id) else {
        return Ok(refuse("refused", json!({"cause": "no-session"})));
    };
    let interval = Duration::from_secs(a.interval.clamp(10, 15));
    let deadline = Instant::now() + Duration::from_secs(a.duration);
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let server = record["server"].as_str().unwrap_or("").to_string();
    let clients: Vec<String> = record["client_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    let mut rounds = 0;
    loop {
        if read_record(&a.studio_id).is_none() {
            print(json!({"status": "ended", "rounds": rounds}));
            return Ok(0);
        }
        let open: BTreeSet<String> = studio_ids(&mut rpc)?.into_iter().collect();
        if !open.contains(&server) {
            print(json!({"status": "closed", "rounds": rounds,
                         "detail": "the test server window is gone; run `harness studio session end`"}));
            return Ok(0);
        }
        let mut failed = Vec::new();
        for id in &clients {
            if op(&mut rpc, id, "Client", json!({"op": "ping"})).is_err() {
                failed.push(id.clone());
            }
        }
        let players = op(&mut rpc, &server, "Server", json!({"op": "players"}))
            .map(|r| r["players"].clone())
            .unwrap_or(Value::Null);
        rounds += 1;
        if Instant::now() + interval > deadline {
            print(json!({"status": "alive", "rounds": rounds, "players": players, "unreachable": failed}));
            return Ok(if failed.is_empty() { 0 } else { 2 });
        }
        std::thread::sleep(interval);
    }
}

fn end(a: EndArgs) -> Result<i32> {
    let Some(record) = read_record(&a.studio_id) else {
        return Ok(refuse("refused", json!({"cause": "no-session"})));
    };
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let mut windows: Vec<String> = record["client_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    let mut ended = false;
    if let Some(server) = record["server"].as_str() {
        windows.push(server.to_string());
        if studio_ids(&mut rpc)?.iter().any(|id| id == server) {
            ended = op(&mut rpc, server, "Server", json!({"op": "end", "reason": "harness-session-end"}))
                .is_ok_and(|r| r["status"] == "ending");
        }
    }
    let open = wait_closed(&mut rpc, &windows, a.timeout)?;
    let restored = restore_flags(&mut rpc, &a.studio_id, &record)?;
    remove_record(&a.studio_id);
    let status = if open.is_empty() { "ended" } else { "still-open" };
    print(json!({"status": status, "end_test": ended, "restored": restored, "open": open}));
    Ok(if open.is_empty() { 0 } else { 2 })
}

// ---------------------------------------------------------------------------------------------
// Attribute wait

#[derive(Parser)]
#[command(name = "studio wait")]
struct WaitArgs {
    /// The Studio to read; an Edit id with a running session reads its test server.
    #[arg(long)]
    studio_id: String,
    /// Escaped `/`-joined instance path or JSON array of names.
    #[arg(long)]
    path: String,
    #[arg(long)]
    attribute: String,
    /// Seconds to wait in all.
    #[arg(long)]
    timeout: u64,
    /// Datamodel: `Server`, `Client` or `Edit`.
    #[arg(long, default_value = "Server")]
    side: String,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

fn wait(a: WaitArgs) -> Result<i32> {
    let side = match a.side.to_ascii_lowercase().as_str() {
        "server" => "Server",
        "client" => "Client",
        "edit" => "Edit",
        _ => bail!("--side must be Server, Client or Edit"),
    };
    let path = instance_path(&a.path)?;
    let target = match (side, read_record(&a.studio_id)) {
        ("Server", Some(record)) => record["server"].as_str().unwrap_or(&a.studio_id).to_string(),
        _ => a.studio_id.clone(),
    };
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let deadline = Instant::now() + Duration::from_secs(a.timeout);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now()).as_secs_f64();
        let seconds = remaining.clamp(0.0, 10.0);
        let reply = op(&mut rpc, &target, side, json!({"op": "wait", "path": path,
            "attribute": a.attribute, "seconds": seconds}))?;
        let last = match reply["status"].as_str() {
            Some("done") => {
                print(json!({"status": "done", "path": path, "attribute": a.attribute, "value": reply["value"]}));
                return Ok(0);
            }
            Some(status) => status.to_string(),
            None => bail!("studio-reply-unparseable: wait returned no status"),
        };
        if Instant::now() >= deadline {
            let status = if last == "missing" { "missing" } else { "unrun" };
            return Ok(refuse(status, json!({"path": path, "attribute": a.attribute,
                "timeout": a.timeout, "studio_id": target})));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn parse<T: Parser>(name: &str, args: &[OsString]) -> std::result::Result<T, i32> {
    let mut argv = vec![OsString::from(name)];
    argv.extend_from_slice(args);
    T::try_parse_from(argv).map_err(|e| {
        let _ = e.print();
        if e.use_stderr() {
            2
        } else {
            0
        }
    })
}

/// `studio session <start|keepalive|end>`.
pub fn run_session(args: &[OsString]) -> Result<i32> {
    let action = args.first().and_then(|a| a.to_str()).unwrap_or("");
    let rest = args.get(1..).unwrap_or_default();
    environment(match action {
        "start" => match parse::<StartArgs>("studio session start", rest) {
            Ok(a) => start(a),
            Err(code) => Ok(code),
        },
        "keepalive" => match parse::<KeepaliveArgs>("studio session keepalive", rest) {
            Ok(a) => keepalive(a),
            Err(code) => Ok(code),
        },
        "end" => match parse::<EndArgs>("studio session end", rest) {
            Ok(a) => end(a),
            Err(code) => Ok(code),
        },
        _ => {
            println!("usage: harness studio session <start|keepalive|end> --studio-id <id> ...");
            Ok(2)
        }
    })
}

pub fn run_wait(args: &[OsString]) -> Result<i32> {
    environment(match parse::<WaitArgs>("studio wait", args) {
        Ok(a) => wait(a),
        Err(code) => Ok(code),
    })
}

pub fn run_sessions(args: &[OsString]) -> Result<i32> {
    match parse::<SessionsArgs>("studio sessions", args) {
        Ok(a) => sessions(a),
        Err(code) => Ok(code),
    }
}

pub fn run_window(args: &[OsString]) -> Result<i32> {
    match parse::<WindowArgs>("studio window", args) {
        Ok(a) => window(a),
        Err(code) => Ok(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ps_roles_and_edit_pids() {
        let text = "  100 01:00:00 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -protocolString roblox-studio:1+launchmode:edit+task:EditPlace+placeId:7+universeId:1\n\
                    101 00:10 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -editpid 100 -placeId 7 -task StartServer\n\
                    102 00:09 /Applications/RobloxStudio.app/Contents/MacOS/StudioMCP\n";
        let listed = parse_ps(text);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].role, "edit");
        assert_eq!(listed[0].place_id, Some(7));
        assert_eq!(listed[1].editpid, Some(100));
    }

    #[test]
    fn sizes_and_paths_parse() {
        assert_eq!(parse_size("1280x720").unwrap(), (1280, 720));
        assert!(parse_size("10x10").is_err());
        assert_eq!(instance_path(r#"["A","B.C"]"#).unwrap(), "A/B.C");
        assert_eq!(instance_path("A/LIVE.X").unwrap(), "A/LIVE.X");
    }
}
