//! `studio session`, `studio wait`, `studio sessions` and `studio window`: test sessions
//! started from an Edit Studio, attribute waits in their windows, and Studio processes and
//! windows addressed by the tags the language-server broker holds. Every Studio call is short;
//! the launch and EndTest run in spawned threads inside Studio.
use crate::studio_link::{
    check_writable, decode_reply, is_transport_error, luau_request,
    screen::{harness, hold_lease, lease_owner, Lease},
    StudioRpc,
};
use anyhow::{anyhow, bail, ensure, Result};
use clap::{Parser, ValueEnum};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant, SystemTime},
};

pub mod collect;
mod logs;
mod network;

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
fn focused_datamodel(rpc: &mut StudioRpc, studio_id: &str) -> Option<Side> {
    let text = rpc.call("get_studio_state", json!({}), Some(studio_id)).ok()?;
    let re = Regex::new(r"Focused DataModel[^:\n]*:\s*(Server|Client)").unwrap();
    re.captures(&text).and_then(|c| Side::from_str(&c[1], false).ok())
}

/// A datamodel of a Studio window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "PascalCase")]
pub(crate) enum Side {
    Server,
    Client,
    Edit,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Server => "Server",
            Side::Client => "Client",
            Side::Edit => "Edit",
        }
    }
}

/// The datamodels a window has, from `get_studio_state`.
fn datamodels(rpc: &mut StudioRpc, studio_id: &str) -> Result<Vec<Side>> {
    let text = rpc.call("get_studio_state", json!({}), Some(studio_id))?;
    let line = Regex::new(r"Available DataModels[^:\n]*:([^\n]*)").unwrap();
    let listed = line.captures(&text).map_or("", |c| c.get(1).unwrap().as_str());
    let sides = [Side::Server, Side::Client, Side::Edit];
    Ok(sides
        .into_iter()
        .filter(|side| listed.split(',').any(|name| name.trim() == side.name()))
        .collect())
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

/// The session record that holds the window `studio_id`, with its Edit id.
fn recorded(studio_id: &str) -> Option<(String, Value)> {
    if let Some(record) = read_record(studio_id) {
        return Some((studio_id.to_string(), record));
    }
    fs::read_dir(".harness/sessions").ok()?.flatten().find_map(|entry| {
        let record: Value = serde_json::from_slice(&fs::read(entry.path()).ok()?).ok()?;
        let holds = record_windows(&record).iter().any(|w| w.studio_id == studio_id);
        holds.then(|| (record["studio_id"].as_str().unwrap_or_default().to_string(), record))
    })
}

fn record_windows(record: &Value) -> Vec<Target> {
    let windows = record["windows"].as_array().into_iter().flatten();
    windows
        .filter_map(|w| {
            Some(Target {
                studio_id: w["studio_id"].as_str()?.to_string(),
                tag: None,
                side: Side::from_str(w["side"].as_str()?, false).ok()?,
                player: w["player"].as_str().map(str::to_string),
            })
        })
        .collect()
}

/// Whether the test `record` describes still has a window open, or is being launched by a living
/// harness process.
fn session_lives(rpc: &mut StudioRpc, record: &Value, edit: &str) -> Result<bool> {
    let windows = record_windows(record);
    if windows.is_empty() {
        return Ok(record["pid"].as_i64().is_some_and(crate::coord::alive));
    }
    Ok(!open_windows(rpc, &windows, edit)?.is_empty())
}

/// The LIVE scripts of the Edit window with their Enabled flags, and whether it plays.
fn live_scripts(rpc: &mut StudioRpc, studio_id: &str) -> Result<(Vec<Value>, bool)> {
    let live = op(rpc, studio_id, "Edit", json!({"op": "live"}))?;
    Ok((live["scripts"].as_array().cloned().unwrap_or_default(), live["running"] == true))
}

fn set_flags(rpc: &mut StudioRpc, studio_id: &str, flags: &[Value]) -> Result<usize> {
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

/// Restores the recorded Enabled flags in Edit. A script that has gone since needs none.
fn restore_flags(rpc: &mut StudioRpc, studio_id: &str, record: &Value) -> Result<usize> {
    let mut flags = record["flags"].as_array().cloned().unwrap_or_default();
    if flags.is_empty() {
        return Ok(0);
    }
    let (scripts, _) = live_scripts(rpc, studio_id)?;
    flags.retain(|flag| scripts.iter().any(|s| s["path"] == flag["path"]));
    set_flags(rpc, studio_id, &flags)
}

// ---------------------------------------------------------------------------------------------
// Processes

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StudioProcess {
    pub pid: u32,
    /// Start time as `ps` prints it; with the pid it names one process. Empty when not listed.
    pub start: String,
    pub etime: String,
    /// `server` or `client` for a test process, else `edit`.
    pub role: String,
    pub editpid: Option<u32>,
    pub place_id: Option<u64>,
}

/// Studio processes in `ps -axo pid=,lstart=,etime=,command=` output, with or without `lstart`.
/// StudioMCP and crash handlers are left out. An Edit Studio opened by hand has a command line
/// without arguments, so a process is Edit when it carries no test task or when a test process
/// names it as its `editpid`.
pub fn parse_ps(text: &str) -> Vec<StudioProcess> {
    let editpid = Regex::new(r"-editpid\s+(\d+)").unwrap();
    let place = Regex::new(r#"(?i)placeId"?[:=\s]+(\d+)"#).unwrap();
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace().peekable();
        let Some(pid) = parts.next() else {
            continue;
        };
        // `Wed Dec 23 13:39:54 2026`
        let dated = parts.peek().is_some_and(|w| w.starts_with(|c: char| c.is_ascii_uppercase()));
        let start = parts.by_ref().take(if dated { 5 } else { 0 }).collect::<Vec<_>>().join(" ");
        let Some(etime) = parts.next() else {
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
        } else {
            "edit"
        };
        out.push(StudioProcess {
            pid,
            start,
            etime: etime.to_string(),
            role: role.to_string(),
            editpid: editpid.captures(&command).and_then(|c| c[1].parse().ok()),
            place_id: place.captures(&command).and_then(|c| c[1].parse().ok()),
        });
    }
    let named: BTreeSet<u32> = out.iter().filter_map(|p| p.editpid).collect();
    for process in out.iter_mut().filter(|p| named.contains(&p.pid)) {
        process.role = "edit".into();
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
        Ok(parse_ps(&self.listing()?))
    }

    fn listing(&self) -> Result<String> {
        let output = match &self.ps_cmd {
            Some(argv) => Command::new(&argv[0]).args(&argv[1..]).output()?,
            None => Command::new("ps")
                .args(["-axo", "pid=,lstart=,etime=,command="])
                .env("LC_ALL", "C")
                .output()?,
        };
        ensure!(output.status.success(), "ps-failed: the process listing failed");
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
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

    /// The test server and clients that the Edit process `editpid` launched.
    fn tests_of(&self, editpid: u32) -> Result<Vec<u32>> {
        let test = |p: &StudioProcess| {
            p.editpid == Some(editpid)
                && p.pid != editpid
                && matches!(p.role.as_str(), "server" | "client")
        };
        Ok(self.list()?.iter().filter(|p| test(p)).map(|p| p.pid).collect())
    }

    /// Waits until the test processes of `editpid` have exited and returns those still running.
    fn wait_exited(&self, editpid: u32, wait: Duration) -> Result<Vec<u32>> {
        let deadline = Instant::now() + wait;
        loop {
            let left = self.tests_of(editpid)?;
            if left.is_empty() || Instant::now() >= deadline {
                return Ok(left);
            }
            std::thread::sleep(POLL);
        }
    }

    /// Stops the test server and clients that the Edit window `edit` launched; never the Edit
    /// process. Returns the pids ended and those still running.
    fn end_tests(&self, edit: &Tagged, grace: Duration) -> Result<(Vec<u32>, Vec<u32>)> {
        let editpid = edit.pid;
        ensure!(
            edit.role == "edit",
            "not-edit: {} is a {} window; name the Edit window that started the test",
            edit.tag,
            edit.role
        );
        let listed = self.list()?;
        ensure!(
            listed.iter().any(|p| p.pid == editpid && p.start == edit.start),
            "ended-tag: the window {} has closed",
            edit.tag
        );
        let targets = self.tests_of(editpid)?;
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

// ---------------------------------------------------------------------------------------------
// Tags

/// A living Studio window, from the broker's tag table.
struct Tagged {
    tag: String,
    pid: u32,
    start: String,
    role: String,
    studio_id: Option<String>,
    why: String,
}

impl Tagged {
    fn new(row: &Value) -> Self {
        let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
        Self {
            tag: text("tag"),
            pid: row["pid"].as_u64().unwrap_or_default() as u32,
            start: text("start"),
            role: text("role"),
            studio_id: row["studio_id"].as_str().map(str::to_string),
            why: text("why"),
        }
    }
}

/// The broker's windows as they are now.
fn windows(tag: Option<&str>) -> Result<Value> {
    crate::lsp::windows(&std::env::current_dir()?, tag)
}

fn rows(windows: &Value) -> &[Value] {
    windows["windows"].as_array().map_or(&[], Vec::as_slice)
}

/// The living window `tag` names and every living window, or the exit code of a printed refusal
/// that lists the living tags.
fn tagged_row(tag: &str) -> Result<std::result::Result<(Value, Value), i32>> {
    let windows = windows(Some(tag))?;
    if let Some(row) = rows(&windows).iter().find(|r| r["tag"] == tag).cloned() {
        return Ok(Ok((row, windows)));
    }
    let (cause, detail) = if windows["ended"] == true {
        ("ended-tag", "the window this tag named has closed")
    } else {
        ("unknown-tag", "no window has this tag; tags are new after the broker restarts")
    };
    let living: Vec<Value> = rows(&windows)
        .iter()
        .map(|r| json!({"tag": r["tag"], "role": r["role"], "place": r["place"], "studio_id": r["studio_id"]}))
        .collect();
    Ok(Err(refuse(
        "refused",
        json!({"cause": cause, "tag": tag, "detail": detail, "living": living}),
    )))
}

/// The living window `tag` names, or the exit code of a printed refusal.
fn tagged(tag: &str) -> Result<std::result::Result<Tagged, i32>> {
    Ok(tagged_row(tag)?.map(|(row, _)| Tagged::new(&row)))
}

/// The living window tied to `studio_id`, or the exit code of a printed refusal.
fn tied(studio_id: &str) -> Result<std::result::Result<Tagged, i32>> {
    let windows = windows(None)?;
    if let Some(row) = rows(&windows).iter().find(|r| r["studio_id"] == studio_id) {
        return Ok(Ok(Tagged::new(row)));
    }
    let untied = windows["untied"].as_array().into_iter().flatten();
    let why = untied.clone().find(|u| u["studio_id"] == studio_id).map(|u| u["why"].clone());
    Ok(Err(refuse("refused", json!({"cause": "unsure-match", "studio_id": studio_id,
        "detail": why.unwrap_or_else(|| json!("no window is tied to this studio_id"))}))))
}

/// The Edit Studio a session command names, with its `studio_id`, or the exit code of a
/// printed refusal.
fn edit_studio(name: &EditName) -> Result<std::result::Result<(Tagged, String), i32>> {
    let found = match (&name.tag, &name.studio_id) {
        (Some(tag), _) => tagged(tag)?,
        (None, Some(id)) => tied(id)?,
        (None, None) => bail!("--tag names the Edit window; list tags with `harness studio sessions`"),
    };
    let edit = match found {
        Ok(edit) => edit,
        Err(code) => return Ok(Err(code)),
    };
    if matches!(edit.role.as_str(), "server" | "client") {
        return Ok(Err(refuse("refused", json!({"cause": "not-edit", "tag": edit.tag,
            "role": edit.role, "detail": "name the Edit window, not a test window"}))));
    }
    Ok(match edit.studio_id.clone() {
        Some(id) => Ok((edit, id)),
        None => Err(refuse("refused", json!({"cause": "unsure-match", "tag": edit.tag,
            "detail": edit.why}))),
    })
}

#[derive(clap::Args)]
struct EditName {
    /// The Edit window's tag from `harness studio sessions`.
    #[arg(long)]
    tag: Option<String>,
    /// What `--place <Name>` becomes before the command runs.
    #[arg(long, hide = true, conflicts_with = "tag")]
    studio_id: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Windows a command names

/// One window and the datamodel to use in it.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    studio_id: String,
    tag: Option<String>,
    side: Side,
    player: Option<String>,
}

impl Target {
    fn new(studio_id: &str, tag: Option<&str>, side: Side) -> Self {
        Self {
            studio_id: studio_id.to_string(),
            tag: tag.map(str::to_string),
            side,
            player: None,
        }
    }

    /// The window as replies name it.
    fn row(&self) -> Value {
        let mut row = json!({"studio_id": self.studio_id, "tag": self.tag, "side": self.side.name()});
        if self.side == Side::Client {
            row["player"] = json!(self.player);
        }
        row
    }
}

/// Runs one session op in a window's datamodel.
fn ask(rpc: &mut StudioRpc, target: &Target, request: Value) -> Result<Value> {
    op(rpc, &target.studio_id, target.side.name(), request)
}

/// A running test. Its windows are those of its own processes, or the Edit window itself for a
/// server-only run and a solo playtest.
#[derive(Clone)]
struct Test {
    /// The Edit window's Studio ID; empty when the connector entry is not matched.
    edit: String,
    windows: Vec<Target>,
    /// Test windows whose Studio ID is not known, as reply rows.
    unmatched: Vec<Value>,
    /// What `session start` recorded, when it started the test.
    record: Option<Value>,
}

impl Test {
    fn on(&self, side: Side) -> Vec<Target> {
        self.windows.iter().filter(|w| w.side == side).cloned().collect()
    }
}

/// The test a broker row belongs to: the row's own test, or the one its Edit window runs.
fn test_of(rpc: &mut StudioRpc, row: &Value, windows: &Value) -> Result<Option<Test>> {
    let pid = if row["editpid"].is_null() { &row["pid"] } else { &row["editpid"] };
    let edit = rows(windows).iter().find(|r| r["pid"] == *pid).unwrap_or(&Value::Null);
    let edit_id = edit["studio_id"].as_str().unwrap_or_default().to_string();
    let mut test = Test { edit: edit_id, windows: Vec::new(), unmatched: Vec::new(), record: None };
    for r in rows(windows).iter().filter(|r| r["editpid"] == *pid) {
        let side = match r["role"].as_str() {
            Some("server") => Side::Server,
            Some("client") => Side::Client,
            _ => continue,
        };
        match r["studio_id"].as_str() {
            Some(id) => test.windows.push(Target::new(id, r["tag"].as_str(), side)),
            None => test.unmatched.push(
                json!({"studio_id": null, "tag": r["tag"], "side": side.name(), "why": r["why"]}),
            ),
        }
    }
    if test.windows.is_empty() && test.unmatched.is_empty() && !test.edit.is_empty() {
        for side in datamodels(rpc, &test.edit)? {
            if side != Side::Edit {
                test.windows.push(Target::new(&test.edit, edit["tag"].as_str(), side));
            }
        }
    }
    if let Some((_, record)) = recorded(&test.edit) {
        let mut known = record_windows(&record);
        let same = |a: &Target, b: &Target| a.studio_id == b.studio_id && a.side == b.side;
        // The record names windows the broker could not match. A matched window it lacks belongs to
        // a later test.
        if !known.is_empty() && test.windows.iter().all(|w| known.iter().any(|k| same(k, w))) {
            for window in &mut known {
                window.tag = test.windows.iter().find(|w| same(w, window)).and_then(|w| w.tag.clone());
            }
            test.windows = known;
            test.unmatched.clear();
            test.record = Some(record);
        }
    }
    test.windows.sort_by_key(|w| w.side != Side::Server);
    Ok(Some(test).filter(|t| !t.windows.is_empty() || !t.unmatched.is_empty()))
}

#[derive(clap::Args)]
struct WindowNames {
    /// Window tag from `harness studio sessions`; repeat it for several windows. An Edit tag
    /// stands for the test that Edit window runs.
    #[arg(long, required_unless_present = "studio_id")]
    tag: Vec<String>,
    /// Studio ID in place of a tag; repeat it for several windows.
    #[arg(long)]
    studio_id: Vec<String>,
}

/// A window a command names, with the test it belongs to.
struct Named {
    window: Target,
    test: Option<Test>,
}

fn named_by_tag(rpc: &mut StudioRpc, tag: &str) -> Result<std::result::Result<Named, i32>> {
    let (row, windows) = match tagged_row(tag)? {
        Ok(found) => found,
        Err(code) => return Ok(Err(code)),
    };
    let Some(id) = row["studio_id"].as_str() else {
        return Ok(Err(refuse("refused", json!({"cause": "unsure-match", "tag": tag, "detail": row["why"]}))));
    };
    let side = match row["role"].as_str() {
        Some("server") => Side::Server,
        Some("client") => Side::Client,
        _ => Side::Edit,
    };
    let test = test_of(rpc, &row, &windows)?;
    Ok(Ok(Named { window: Target::new(id, Some(tag), side), test }))
}

/// A window named by Studio ID. The session record and the connector tell a test window apart;
/// the broker is asked only when there is no record and `side` is not the Edit datamodel.
fn named_by_id(rpc: &mut StudioRpc, id: &str, side: Option<Side>) -> Result<Named> {
    if !studio_ids(rpc)?.iter().any(|open| open == id) {
        bail!("unknown-studio: {id} is not in the Studio list");
    }
    if let Some((edit, record)) = recorded(id) {
        let windows = record_windows(&record);
        let own = windows.iter().find(|w| w.studio_id == id && id != edit).cloned();
        return Ok(Named {
            window: own.unwrap_or_else(|| Target::new(id, None, Side::Edit)),
            test: Some(Test { edit, windows, unmatched: Vec::new(), record: Some(record) }),
        });
    }
    if side == Some(Side::Edit) {
        return Ok(Named { window: Target::new(id, None, Side::Edit), test: None });
    }
    let listed = windows(None).unwrap_or(Value::Null);
    if let Some(row) = rows(&listed).iter().find(|r| r["studio_id"] == id) {
        let side = match row["role"].as_str() {
            Some("server") => Side::Server,
            Some("client") => Side::Client,
            _ => Side::Edit,
        };
        let test = test_of(rpc, row, &listed)?;
        return Ok(Named { window: Target::new(id, row["tag"].as_str(), side), test });
    }
    // Without a broker the window's own datamodels are all there is to go by.
    let sides = datamodels(rpc, id)?;
    let test_window = !sides.is_empty() && !sides.contains(&Side::Edit);
    let own: Vec<Target> = sides
        .into_iter()
        .filter(|side| *side != Side::Edit)
        .map(|side| Target::new(id, None, side))
        .collect();
    Ok(Named {
        window: Target::new(id, None, if test_window { own[0].side } else { Side::Edit }),
        test: (!own.is_empty()).then(|| Test {
            edit: if test_window { String::new() } else { id.to_string() },
            windows: own,
            unmatched: Vec::new(),
            record: None,
        }),
    })
}

/// The windows `names` stand for, and the tests they belong to, or the exit code of a printed
/// refusal. A test window stands for itself. An Edit window stands for its test's windows on
/// `side`, by default the server; with `every`, for all of them; for itself on `Edit`, or when
/// it runs no test and no side is asked for.
fn targets(
    rpc: &mut StudioRpc,
    names: &WindowNames,
    side: Option<Side>,
    every: bool,
) -> Result<std::result::Result<(Vec<Target>, Vec<Test>), i32>> {
    let mut found: Vec<Target> = Vec::new();
    let mut tests: Vec<Test> = Vec::new();
    let mut all = Vec::new();
    for tag in &names.tag {
        match named_by_tag(rpc, tag)? {
            Ok(named) => all.push(named),
            Err(code) => return Ok(Err(code)),
        }
    }
    for id in &names.studio_id {
        all.push(named_by_id(rpc, id, side)?);
    }
    for Named { window, test } in all {
        let picked = match (&test, side) {
            _ if window.side != Side::Edit => vec![window.clone()],
            (_, Some(Side::Edit)) | (None, None) => vec![window.clone()],
            (Some(test), None) if every => test.windows.clone(),
            (Some(test), side) => test.on(side.unwrap_or(Side::Server)),
            (None, Some(_)) => Vec::new(),
        };
        if picked.is_empty() {
            return Ok(Err(refuse("refused", json!({"cause": "no-test-window", "window": window.row(),
                "side": side.unwrap_or(Side::Server).name(),
                "unmatched": test.map(|t| t.unmatched).unwrap_or_default(),
                "detail": "this Edit window runs no test with a known window on that side"}))));
        }
        for target in picked {
            if !found.iter().any(|t| t.studio_id == target.studio_id && t.side == target.side) {
                found.push(target);
            }
        }
        if let Some(test) = test.filter(|t| !tests.iter().any(|known| known.windows == t.windows)) {
            tests.push(test);
        }
    }
    Ok(Ok((found, tests)))
}

/// Those of `windows` that are still open. The Edit window itself counts while it plays.
fn open_windows(rpc: &mut StudioRpc, windows: &[Target], edit: &str) -> Result<Vec<Target>> {
    let studios = rpc.list_studios()?;
    Ok(windows
        .iter()
        .filter(|w| {
            studios
                .iter()
                .any(|s| s["id"] == w.studio_id.as_str() && (w.studio_id != edit || s["mode"] == "Play"))
        })
        .cloned()
        .collect())
}

#[derive(Parser)]
#[command(name = "studio sessions")]
struct SessionsArgs {
    /// Tag of the Edit window whose test server and clients to stop.
    #[arg(long)]
    end: Option<String>,
    #[arg(long, hide = true)]
    ps_cmd: Option<String>,
    #[arg(long, hide = true)]
    kill_cmd: Option<String>,
    #[arg(long, hide = true)]
    window_cmd: Option<String>,
}

fn sessions(a: SessionsArgs) -> Result<i32> {
    if let Some(tag) = a.end {
        let edit = match tagged(&tag)? {
            Ok(edit) => edit,
            Err(code) => return Ok(code),
        };
        let control = ProcessControl::new(a.ps_cmd.as_deref(), a.kill_cmd.as_deref())?;
        return match control.end_tests(&edit, Duration::from_secs(10)) {
            Ok((ended, left)) => {
                let code = if left.is_empty() { 0 } else { 2 };
                print(json!({"status": if left.is_empty() {"ended"} else {"still-running"},
                             "tag": tag, "ended": ended, "running": left}));
                Ok(code)
            }
            Err(e) => Ok(refuse("refused", json!({"tag": tag, "detail": format!("{e:#}")}))),
        };
    }
    let windows = windows(None)?;
    let control = WindowControl::new(a.window_cmd.as_deref())?;
    // Titles come from one System Events call per process, so they are read side by side.
    let processes: Vec<Value> = std::thread::scope(|scope| {
        let reads: Vec<_> = rows(&windows)
            .iter()
            .map(|row| {
                let control = &control;
                scope.spawn(move || {
                    let mut row = row.clone();
                    let titles = control.titles(row["pid"].as_u64().unwrap_or_default() as u32);
                    row["title"] = match titles.map(|t| main_window(&t)) {
                        Ok(Ok((_, title))) => json!(title),
                        _ => Value::Null,
                    };
                    row
                })
            })
            .collect();
        reads.into_iter().map(|r| r.join().unwrap()).collect()
    });
    print(json!({"status": "listed", "processes": processes, "untied": windows["untied"]}));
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

    /// Window titles in System Events order; an untitled window has an empty line.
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
            .collect())
    }

    pub fn resize(&self, pid: u32, index: usize, title: &str, w: u32, h: u32) -> Result<String> {
        // Name the window by index each time; a stored window reference names its process by name
        // and can resolve to another Studio process.
        let script = format!(
            "tell application \"System Events\"\n tell (first application process whose unix id is {pid})\n  if name of window {index} is not {} then error \"title-changed\"\n  set size of window {index} to {{{w}, {h}}}\n  set s to size of window {index}\n  return ((item 1 of s) as text) & \"x\" & ((item 2 of s) as text)\n end tell\nend tell",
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

/// The 1-based index and title of a Studio process's main window among its window titles, or
/// the cause when there is not exactly one. Panels a user floats keep their own names.
fn main_window(titles: &[String]) -> std::result::Result<(usize, String), &'static str> {
    let mut main = titles.iter().enumerate().filter(|(_, t)| t.ends_with("Roblox Studio"));
    match (main.next(), main.next()) {
        (Some((index, title)), None) => Ok((index + 1, title.clone())),
        (None, _) => Err("no-window"),
        _ => Err("ambiguous-window"),
    }
}

#[derive(Parser)]
#[command(name = "studio window")]
struct WindowArgs {
    /// The window's tag from `harness studio sessions`.
    #[arg(long)]
    tag: String,
    /// New size as `<width>x<height>`. A client's 3D view was 396 points narrower and 294 shorter
    /// than its window, measured on macOS in one panel layout.
    #[arg(long)]
    size: String,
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
    let window = match tagged(&a.tag)? {
        Ok(window) => window,
        Err(code) => return Ok(code),
    };
    let control = WindowControl::new(a.window_cmd.as_deref())?;
    let mut titles = control.titles(window.pid)?;
    let (index, title) = match main_window(&titles) {
        Ok(found) => found,
        Err(cause) => {
            titles.retain(|t| !t.is_empty());
            return Ok(refuse("refused", json!({"cause": cause, "tag": a.tag, "titles": titles,
                "detail": "the process must show exactly one window titled `... Roblox Studio`"})));
        }
    };
    let size = control.resize(window.pid, index, &title, w, h)?;
    print(json!({"status": "resized", "tag": a.tag, "role": window.role, "title": title,
                 "size": size, "requested": format!("{w}x{h}")}));
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// The drive lease of a session

/// Renews the drive lease a session runs under. Returns `held` or why it is not.
fn renew(lease: &Lease) -> Value {
    match hold_lease(lease, "start_stop_play") {
        Ok(Ok(_)) => json!("held"),
        Ok(Err(refusal)) => refusal,
        Err(error) => json!({"cause": "drive-lease", "detail": format!("{error:#}")}),
    }
}

/// The lease a session record names, or `given` when it names none.
fn recorded_lease(given: Lease, record: Option<&Value>) -> Lease {
    match record.map(|r| &r["lease"]) {
        Some(lease) if given.owner.is_none() && lease["owner"].is_string() => Lease {
            owner: lease["owner"].as_str().map(str::to_string),
            lease: lease["number"].as_i64(),
        },
        _ => given,
    }
}

/// Holds the drive lease for a start, after up to `seconds` in line for it.
fn take_turn(lease: &Lease, seconds: u64) -> Result<std::result::Result<String, Value>> {
    if let (Some(owner), None) = (lease_owner(lease), lease.lease) {
        if seconds > 0 {
            let held = format!("{owner}:drive");
            harness(
                &["coord", "begin", "--drive", "--owner", &held, "--parent", &owner,
                  "--ttl", "600", "--wait", &seconds.to_string()],
                "",
            )?;
        }
    }
    hold_lease(lease, "start_stop_play")
}

/// The refusal for a caller whose `--owner` is not the one that runs the recorded session, while
/// that one still holds the drive lease. Without the lease the session is abandoned.
fn other_owner(given: &Lease, record: Option<&Value>) -> Result<Option<Value>> {
    let Some((owner, holder)) = given.owner.as_deref().zip(record.and_then(|r| r["lease"]["owner"].as_str()))
    else {
        return Ok(None);
    };
    if owner == holder {
        return Ok(None);
    }
    let held = harness(&["coord", "check", "--drive"], "")?["owners"][0]
        .as_str()
        .is_some_and(|name| name.trim_end_matches(":drive") == holder);
    Ok(held.then(|| json!({"cause": "other-owner", "owner": holder,
        "detail": format!("{holder} runs this session and holds the drive lease")})))
}

/// Releases the lease `session start` took. A lease the caller numbered stays the caller's.
fn release(lease: &Value) -> Value {
    if !lease["number"].is_null() {
        return json!("kept");
    }
    let owner = lease["owner"].as_str().unwrap_or_default();
    let held = format!("{owner}:drive");
    let released = harness(&["coord", "begin", "--drive", "--owner", &held, "--parent", owner], "")
        .and_then(|reply| match reply["lease"].as_i64() {
            Some(number) => harness(
                &["coord", "end", "--owner", &held, "--lease", &number.to_string()],
                "",
            ),
            None => Ok(reply),
        });
    match released {
        Ok(reply) if reply["state"] == "ended" => json!("released"),
        Ok(reply) => reply,
        Err(error) => json!(format!("{error:#}")),
    }
}

// ---------------------------------------------------------------------------------------------
// Session start, keepalive and end

#[derive(Parser)]
#[command(name = "studio session start")]
struct StartArgs {
    #[command(flatten)]
    edit: EditName,
    /// Test clients, 0 to 8. With 0 the Edit window itself runs the server and no player joins.
    #[arg(long)]
    clients: u32,
    /// The one LIVE pair to enable, as `LIVE.<Name>` or `<Name>`. Without it every LIVE script
    /// is off during the test.
    #[arg(long)]
    enable: Vec<String>,
    /// Test arguments as a JSON object; `SkipReview` is always true.
    #[arg(long)]
    args: Option<String>,
    /// Seconds to wait for every player before a start counts as hung. A new window can look
    /// unresponsive for up to 30 s and still run, so keep it above that.
    #[arg(long, default_value_t = 90)]
    timeout: u64,
    /// Seconds to wait after a hung test closes before the one relaunch.
    #[arg(long, default_value_t = 20)]
    settle: u64,
    /// Seconds to wait in line for the drive lease.
    #[arg(long, default_value_t = 0)]
    wait: u64,
    #[command(flatten)]
    lease: Lease,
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
    /// Tag of the Edit window, or of any window of its test.
    #[arg(long, required_unless_present = "studio_id", conflicts_with = "studio_id")]
    tag: Option<String>,
    /// Studio ID in place of the tag.
    #[arg(long)]
    studio_id: Option<String>,
    /// Seconds to keep going; 0 runs one round.
    #[arg(long = "for", default_value_t = 0)]
    duration: u64,
    /// Seconds between rounds, 10 to 15.
    #[arg(long, default_value_t = 12)]
    interval: u64,
    #[command(flatten)]
    lease: Lease,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

#[derive(Parser)]
#[command(name = "studio session end")]
struct EndArgs {
    #[command(flatten)]
    edit: EditName,
    /// Seconds to wait for the test windows and their processes to close.
    #[arg(long, default_value_t = 30)]
    timeout: u64,
    /// Leave every LIVE script off, also those that were on before the test. Works without a
    /// session too.
    #[arg(long)]
    live_off: bool,
    #[command(flatten)]
    lease: Lease,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
    #[arg(long, hide = true)]
    ps_cmd: Option<String>,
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
    Ready(Vec<Target>),
    Hung { reason: String, windows: Vec<Target>, unknown: Vec<String> },
    Failed(String),
}

/// Launches the test and waits until its server and every client answer and every player has
/// joined. Without clients the server runs in the Edit window itself.
fn launch(rpc: &mut StudioRpc, a: &StartArgs, studio_id: &str, args: &Value) -> Result<Launch> {
    let before: BTreeSet<String> = studio_ids(rpc)?.into_iter().collect();
    let reply = op(rpc, studio_id, "Edit", json!({"op": "launch", "clients": a.clients, "args": args}))?;
    if reply["status"] != "launching" {
        return Ok(Launch::Failed(reply["reason"].as_str().unwrap_or("launch refused").into()));
    }
    let deadline = Instant::now() + Duration::from_secs(a.timeout);
    let mut windows: Vec<Target> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    if a.clients == 0 {
        windows.push(Target::new(studio_id, None, Side::Server));
    }
    loop {
        let status = op(rpc, studio_id, "Edit", json!({"op": "launch_status"}))?;
        let launch = status["launch"].as_str().unwrap_or("");
        if let Some(error) = launch.strip_prefix("error ") {
            if error.contains("still in progress") {
                return Ok(Launch::Hung { reason: error.into(), windows: Vec::new(), unknown });
            }
            return Ok(Launch::Failed(error.into()));
        }
        if launch.starts_with("done") {
            let reason = format!("the test ended before every player joined: {launch}");
            // Studio answers `done nil` at once when an earlier test is still closing, and may
            // open the windows all the same.
            return Ok(if a.clients > 0 && launch == "done nil" {
                Launch::Hung { reason, windows, unknown }
            } else {
                Launch::Failed(reason)
            });
        }
        if a.clients > 0 {
            let new: Vec<String> =
                studio_ids(rpc)?.into_iter().filter(|id| !before.contains(id)).collect();
            windows.retain(|w| new.contains(&w.studio_id));
            unknown = new
                .into_iter()
                .filter(|id| !windows.iter().any(|w| w.studio_id == *id))
                .collect();
            unknown.retain(|id| match focused_datamodel(rpc, id) {
                Some(side) => {
                    windows.push(Target::new(id, None, side));
                    false
                }
                None => true,
            });
        }
        let (mut server, mut clients, mut players) = (false, 0, 0);
        for window in &mut windows {
            let Ok(reply) = ask(rpc, window, json!({"op": "ping"})) else {
                continue;
            };
            if window.side == Side::Server {
                server = reply["running"] == true && reply["server"] == true;
                players = reply["players"].as_u64().unwrap_or(0);
            } else if let Some(player) = reply["player"].as_str() {
                window.player = Some(player.to_string());
                clients += 1;
            }
        }
        if server && clients >= a.clients && players >= u64::from(a.clients) {
            windows.sort_by_key(|w| w.side != Side::Server);
            return Ok(Launch::Ready(windows));
        }
        if Instant::now() >= deadline {
            let reason = format!(
                "after {} s: server={server} clients={clients}/{} players={players}",
                a.timeout, a.clients
            );
            return Ok(Launch::Hung { reason, windows, unknown });
        }
        std::thread::sleep(POLL);
    }
}

/// Fills in the tags of `targets`; an unsure match stays without one.
fn add_tags(targets: &mut [Target]) {
    let windows = windows(None).unwrap_or(Value::Null);
    for target in targets {
        let row = rows(&windows).iter().find(|r| r["studio_id"] == target.studio_id.as_str());
        target.tag = row.and_then(|r| r["tag"].as_str().map(str::to_string));
    }
}

/// Waits until none of `windows` is open and returns those that still are.
fn wait_closed(rpc: &mut StudioRpc, windows: &[Target], edit: &str, seconds: u64) -> Result<Vec<Target>> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        let open = open_windows(rpc, windows, edit)?;
        if open.is_empty() || Instant::now() >= deadline {
            return Ok(open);
        }
        std::thread::sleep(POLL);
    }
}

fn reply_rows(targets: &[Target]) -> Vec<Value> {
    targets.iter().map(Target::row).collect()
}

fn start(a: StartArgs) -> Result<i32> {
    if a.enable.len() > 1 {
        return Ok(refuse("refused", json!({"cause": "one-live-pair",
            "detail": "enable one LIVE pair per session, or none", "enable": a.enable})));
    }
    ensure!(a.clients <= 8, "--clients must be 0 to 8");
    let mut args = match &a.args {
        Some(text) => serde_json::from_str::<Value>(text)?,
        None => json!({}),
    };
    ensure!(args.is_object(), "--args must be a JSON object");
    args["SkipReview"] = json!(true);
    let (edit, studio_id) = match edit_studio(&a.edit)? {
        Ok(found) => found,
        Err(code) => return Ok(code),
    };
    let owner = match take_turn(&a.lease, a.wait)? {
        Ok(owner) => owner,
        Err(refusal) => return Ok(refuse("refused", refusal)),
    };
    let lease = json!({"owner": owner, "number": a.lease.lease});
    let result = start_held(&a, &edit, &studio_id, &args, &lease);
    // A session this owner runs keeps the lease.
    if !read_record(&studio_id).is_some_and(|r| r["lease"]["owner"] == lease["owner"]) {
        release(&lease);
    }
    result
}

/// Starts the test under `lease`. The session record is left only when a test runs.
fn start_held(a: &StartArgs, edit: &Tagged, studio_id: &str, args: &Value, lease: &Value) -> Result<i32> {
    let control = ProcessControl::new(a.ps_cmd.as_deref(), a.kill_cmd.as_deref())?;
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let studios = rpc.list_studios()?;
    let entry = studios
        .iter()
        .find(|s| s["id"] == studio_id)
        .ok_or_else(|| anyhow!("unknown-studio: {} is not in the Studio list", studio_id))?;
    check_writable(entry)?;
    let stale = read_record(studio_id);
    if let Some(record) = &stale {
        if session_lives(&mut rpc, record, studio_id)? {
            return Ok(refuse("refused", json!({"cause": "session-active", "live": record["live"],
                "owner": record["lease"]["owner"],
                "detail": "end the running session with `harness studio session end` first"})));
        }
        restore_flags(&mut rpc, studio_id, record)?;
        remove_record(studio_id);
    }

    let wanted = a.enable.first().map(|name| live_name(name));
    let (scripts, running) = live_scripts(&mut rpc, studio_id)?;
    if running {
        return Ok(refuse("refused", json!({"cause": "not-edit", "detail": "stop the playtest first"})));
    }
    let chosen = |script: &Value| wanted.as_deref().is_some_and(|name| script["name"] == name);
    if wanted.is_some() {
        let pair: Vec<&Value> = scripts.iter().filter(|s| chosen(s)).collect();
        let servers = pair.iter().filter(|s| !is_client_half(s)).count();
        let clients = pair.len() - servers;
        if servers != 1 || clients > 1 {
            return Ok(refuse("refused", json!({"cause": if pair.is_empty() {"missing"} else {"ambiguous"},
                "live": wanted, "servers": servers, "clients": clients,
                "detail": "a LIVE pair is one server Script and at most one client script with the same name"})));
        }
    }
    // Enable the pair, disable every other enabled LIVE script, and record the originals.
    let mut set = Vec::new();
    let mut flags = Vec::new();
    for script in &scripts {
        let want = chosen(script);
        if script["enabled"].as_bool() != Some(want) {
            set.push(json!({"path": script["path"], "enabled": want}));
            flags.push(json!({"path": script["path"], "enabled": script["enabled"]}));
        }
    }
    // LIVE scripts that were on at rest run in every plain playtest and come back on at the end.
    let left_on = on_paths(&scripts);
    let mut record = json!({"studio_id": studio_id, "live": wanted, "clients": a.clients,
                            "flags": flags, "windows": [], "lease": lease, "pid": std::process::id()});
    // `None` once the test runs, else the refusal to print after the flags are back.
    let outcome = (|| -> Result<Option<(&str, Value)>> {
        write_record(studio_id, &record)?;
        if !set.is_empty() {
            rpc.ensure_writable(Some(studio_id))?;
            let reply = op(&mut rpc, studio_id, "Edit", json!({"op": "flags", "set": set}))?;
            if reply["status"] != "set" {
                record["flags"] = json!([]);
                return Ok(Some(("refused", json!({"cause": "flags", "reply": reply}))));
            }
        }
        let mut attempts = Vec::new();
        let log = logs::mark(&control, edit);
        for attempt in 1..=2 {
            let began = SystemTime::now();
            match launch(&mut rpc, a, studio_id, args)? {
                Launch::Ready(mut windows) => {
                    // Tags stay out of the record: they live in the broker's memory only.
                    record["windows"] = windows
                        .iter()
                        .map(|w| json!({"studio_id": w.studio_id, "side": w.side.name(), "player": w.player}))
                        .collect();
                    write_record(studio_id, &record)?;
                    add_tags(&mut windows);
                    let mut out = json!({"status": "running", "live": wanted, "studio_id": studio_id,
                                         "tag": edit.tag, "windows": reply_rows(&windows),
                                         "attempt": attempt, "hung": attempts});
                    if let Some(record) = &stale {
                        out["recovered"] = json!({"live": record["live"], "owner": record["lease"]["owner"]});
                    }
                    if !left_on.is_empty() {
                        out["left_on"] = json!(left_on);
                    }
                    print(out);
                    return Ok(None);
                }
                Launch::Failed(reason) => {
                    control.end_tests(edit, Duration::from_secs(10))?;
                    return Ok(Some(("failed", json!({"reason": reason, "hung": attempts}))));
                }
                Launch::Hung { reason, mut windows, unknown } => {
                    let joined: Vec<&str> = windows
                        .iter()
                        .filter(|w| w.player.is_some())
                        .map(|w| w.studio_id.as_str())
                        .collect();
                    let lost = if a.clients == 0 {
                        Vec::new()
                    } else {
                        logs::lost_clients(&control, edit, &joined, began)
                    };
                    let signed_out = logs::signed_out(log.as_ref());
                    let in_progress = reason.contains("still in progress");
                    attempts.push(json!({"reason": reason, "lost_clients": lost}));
                    for server in windows.iter().filter(|w| w.side == Side::Server) {
                        let _ = ask(&mut rpc, server, json!({"op": "end", "reason": "harness-hung-start"}));
                    }
                    let (_, left) = control.end_tests(edit, Duration::from_secs(10))?;
                    windows.extend(unknown.iter().map(|id| Target::new(id, None, Side::Client)));
                    let open = wait_closed(&mut rpc, &windows, studio_id, 30)?;
                    if signed_out {
                        return Ok(Some(("signed-out", json!({"attempts": attempts, "open": reply_rows(&open),
                            "tag": edit.tag,
                            "detail": "Studio's Roblox sign-in has lapsed (HTTP 401 in its log), so no test can load the place; ask the developer to sign in in the open Edit window without closing it"}))));
                    }
                    if attempt == 2 || !open.is_empty() {
                        let detail = if in_progress && left.is_empty() && open.is_empty() {
                            "Studio still counts an earlier test as running, with no test process left to stop. When every later launch is refused like this, a launch hung while saving the place; ask the developer to save the place if Edit still answers, then restart Studio"
                        } else {
                            "end the test processes with `harness studio sessions --end <tag>`, wait 20 s, then start again. When every later launch is refused, a launch hung while saving the place, and the developer has to restart Studio"
                        };
                        return Ok(Some(("hung", json!({"attempts": attempts, "open": reply_rows(&open),
                            "tag": edit.tag, "detail": detail}))));
                    }
                    std::thread::sleep(Duration::from_secs(a.settle));
                }
            }
        }
        unreachable!()
    })();
    if matches!(outcome, Ok(None)) {
        return Ok(0);
    }
    let restored = restore_flags(&mut rpc, studio_id, &record);
    remove_record(studio_id);
    let (status, detail) = outcome?.unwrap_or_default();
    restored?;
    Ok(refuse(status, detail))
}

fn keepalive(a: KeepaliveArgs) -> Result<i32> {
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let named = match (&a.tag, &a.studio_id) {
        (Some(tag), _) => match named_by_tag(&mut rpc, tag)? {
            Ok(named) => named,
            Err(code) => return Ok(code),
        },
        (None, id) => named_by_id(&mut rpc, id.as_deref().unwrap_or_default(), None)?,
    };
    let Some(test) = named.test else {
        return Ok(refuse("refused", json!({"cause": "no-test", "window": named.window.row(),
            "detail": "this window runs no test and belongs to none"})));
    };
    if test.windows.is_empty() {
        return Ok(refuse("refused", json!({"cause": "unsure-match", "windows": test.unmatched,
            "detail": "no window of this test has a known Studio ID"})));
    }
    if let Some(refusal) = other_owner(&a.lease, test.record.as_ref())? {
        return Ok(refuse("refused", refusal));
    }
    let lease = recorded_lease(a.lease, test.record.as_ref());
    let interval = Duration::from_secs(a.interval.clamp(10, 15));
    let deadline = Instant::now() + Duration::from_secs(a.duration);
    let mut rounds = 0;
    loop {
        if test.record.is_some() && read_record(&test.edit).is_none() {
            print(json!({"status": "ended", "rounds": rounds}));
            return Ok(0);
        }
        let open = open_windows(&mut rpc, &test.windows, &test.edit)?;
        let servers = test.on(Side::Server);
        if open.is_empty() || !(servers.is_empty() || open.iter().any(|w| w.side == Side::Server)) {
            let detail = if test.record.is_some() {
                "the test server window is gone; run `harness studio session end`"
            } else {
                "the test's windows are gone"
            };
            print(json!({"status": "closed", "rounds": rounds, "detail": detail}));
            return Ok(0);
        }
        let mut players = Value::Null;
        let mut unreachable = test.unmatched.clone();
        for window in &test.windows {
            match ask(&mut rpc, window, json!({"op": "ping"})) {
                Ok(reply) if window.side == Side::Server => players = reply["players"].clone(),
                Ok(_) => {}
                Err(_) => unreachable.push(window.row()),
            }
        }
        let held = renew(&lease);
        rounds += 1;
        if Instant::now() + interval > deadline {
            print(json!({"status": "alive", "rounds": rounds, "players": players,
                         "windows": test.windows.len(), "unreachable": unreachable, "drive_lease": held}));
            return Ok(if unreachable.is_empty() { 0 } else { 2 });
        }
        std::thread::sleep(interval);
    }
}

fn end(a: EndArgs) -> Result<i32> {
    let (edit, studio_id) = match edit_studio(&a.edit)? {
        Ok(found) => found,
        Err(code) => return Ok(code),
    };
    let record = read_record(&studio_id);
    if let Some(refusal) = other_owner(&a.lease, record.as_ref())? {
        return Ok(refuse("refused", refusal));
    }
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let Some(record) = record else {
        let (scripts, running) = live_scripts(&mut rpc, &studio_id)?;
        if a.live_off && !running {
            print(json!({"status": "live-off", "turned_off": turn_off(&mut rpc, &studio_id, &scripts)?}));
            return Ok(0);
        }
        let on = on_paths(&scripts);
        let detail = if on.is_empty() {
            "no session is recorded for this Edit window"
        } else {
            "no session is recorded for this Edit window; turn these LIVE scripts off with --live-off"
        };
        return Ok(refuse("refused", json!({"cause": "no-session", "left_on": on, "detail": detail})));
    };
    let control = ProcessControl::new(a.ps_cmd.as_deref(), None)?;
    let deadline = Instant::now() + Duration::from_secs(a.timeout);
    let windows = record_windows(&record);
    let open = open_windows(&mut rpc, &windows, &studio_id)?;
    let network = network::reset_changed(&mut rpc, &open);
    let ended = open.iter().filter(|w| w.side == Side::Server).any(|server| {
        ask(&mut rpc, server, json!({"op": "end", "reason": "harness-session-end"}))
            .is_ok_and(|r| r["status"] == "ending")
    });
    let open = wait_closed(&mut rpc, &windows, &studio_id, a.timeout)?;
    // Studio lists a window as closed before its process exits, and a start in between fails.
    let left = control.wait_exited(edit.pid, deadline.saturating_duration_since(Instant::now()))?;
    let restored = restore_flags(&mut rpc, &studio_id, &record)?;
    remove_record(&studio_id);
    let closed = open.is_empty() && left.is_empty();
    let mut out = json!({"status": if closed { "ended" } else { "still-open" }, "end_test": ended,
                         "restored": restored, "network_reset": network,
                         "drive_lease": release(&record["lease"]), "open": reply_rows(&open)});
    if !left.is_empty() {
        out["running"] = json!(left);
        out["detail"] = json!(format!("stop the test processes with `harness studio sessions --end {}`", edit.tag));
    }
    let (scripts, _) = live_scripts(&mut rpc, &studio_id)?;
    if a.live_off {
        out["turned_off"] = json!(turn_off(&mut rpc, &studio_id, &scripts)?);
    } else if !on_paths(&scripts).is_empty() {
        out["left_on"] = json!(on_paths(&scripts));
    }
    print(out);
    Ok(if closed { 0 } else { 2 })
}

fn on_paths(scripts: &[Value]) -> Vec<Value> {
    scripts.iter().filter(|s| s["enabled"] == true).map(|s| s["path"].clone()).collect()
}

/// Turns off the LIVE scripts that are on and returns their paths.
fn turn_off(rpc: &mut StudioRpc, studio_id: &str, scripts: &[Value]) -> Result<Vec<Value>> {
    let on = on_paths(scripts);
    let flags: Vec<Value> = on.iter().map(|path| json!({"path": path, "enabled": false})).collect();
    set_flags(rpc, studio_id, &flags)?;
    Ok(on)
}

// ---------------------------------------------------------------------------------------------
// Attribute wait

#[derive(Parser)]
#[command(name = "studio wait")]
struct WaitArgs {
    #[command(flatten)]
    names: WindowNames,
    /// Datamodel of an Edit window's test: `Server` (default) or `Client` for every client.
    /// `Edit` reads the Edit window itself.
    #[arg(long, ignore_case = true)]
    side: Option<Side>,
    /// Escaped `/`-joined instance path or JSON array of names.
    #[arg(long)]
    path: String,
    /// Attribute that ends the wait of a window. `false` counts as not set.
    #[arg(long, default_value = "Done")]
    attribute: String,
    /// Attribute that ends the whole wait with its text. `false` and an empty text do not.
    #[arg(long, default_value = "Error")]
    error_attribute: String,
    /// Attribute printed each time it changes.
    #[arg(long, default_value = "Progress")]
    progress_attribute: String,
    /// Seconds to wait in all.
    #[arg(long)]
    timeout: u64,
    /// Seconds between pokes of the test's other windows. One without calls slows down after
    /// about 30 s.
    #[arg(long, hide = true, default_value_t = 10)]
    poke: u64,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

/// One window of a wait and what its last call found.
struct Watched {
    target: Target,
    status: String,
    value: Value,
    progress: Value,
    detail: Value,
}

impl Watched {
    fn row(&self) -> Value {
        let mut row = self.target.row();
        row["status"] = json!(self.status);
        for (key, value) in [("value", &self.value), ("progress", &self.progress), ("detail", &self.detail)] {
            if !value.is_null() {
                row[key] = value.clone();
            }
        }
        row
    }
}

/// The run ID of a TestSupport run folder, which exists only until its results are collected.
fn run_of(path: &str) -> Option<&str> {
    path.rsplit('/').next()?.strip_prefix("HarnessRun_")
}

fn wait(a: WaitArgs) -> Result<i32> {
    let path = instance_path(&a.path)?;
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let (targets, tests) = match targets(&mut rpc, &a.names, a.side, false)? {
        Ok(found) => found,
        Err(code) => return Ok(code),
    };
    let mut watched: Vec<Watched> = targets
        .into_iter()
        .map(|target| Watched {
            target,
            status: "missing".into(),
            value: Value::Null,
            progress: Value::Null,
            detail: Value::Null,
        })
        .collect();
    let finish = |status: &str, watched: &[Watched]| -> Value {
        json!({"status": status, "path": path, "attribute": a.attribute,
               "windows": watched.iter().map(Watched::row).collect::<Vec<_>>()})
    };
    let deadline = Instant::now() + Duration::from_secs(a.timeout);
    let mut poked = Instant::now();
    loop {
        let pending = watched.iter().filter(|w| w.status != "done").count();
        // Studio holds each call until something changes. Several windows share a short round, so
        // that none waits long for its turn.
        let hold = if pending == 1 { 10.0 } else { 4.0 / pending as f64 };
        for index in 0..watched.len() {
            let window = &mut watched[index];
            if window.status == "done" {
                continue;
            }
            let left = deadline.saturating_duration_since(Instant::now()).as_secs_f64();
            let request = json!({"op": "wait", "path": path, "attribute": a.attribute,
                "error": a.error_attribute, "progress": a.progress_attribute,
                "seen": window.progress, "seconds": hold.min(left)});
            let reply = match ask(&mut rpc, &window.target, request) {
                Ok(reply) => reply,
                Err(error) if is_transport_error(&error) => return Err(error),
                Err(error) => {
                    window.detail = json!(format!("{error:#}"));
                    window.status = "unanswered".into();
                    let named = std::slice::from_ref(&window.target);
                    let edit = tests.iter().map(|t| t.edit.as_str()).find(|id| *id == window.target.studio_id);
                    let in_edit = window.target.side == Side::Edit;
                    if open_windows(&mut rpc, named, edit.filter(|_| !in_edit).unwrap_or_default())?.is_empty() {
                        window.status = "closed".into();
                        print(finish("closed", &watched));
                        return Ok(2);
                    }
                    std::thread::sleep(POLL);
                    continue;
                }
            };
            window.detail = Value::Null;
            window.status = reply["status"]
                .as_str()
                .ok_or_else(|| anyhow!("studio-reply-unparseable: wait returned no status"))?
                .to_string();
            if !reply["progress"].is_null() && reply["progress"] != window.progress {
                window.progress = reply["progress"].clone();
                let mut row = window.target.row();
                row["status"] = json!("progress");
                row["progress"] = window.progress.clone();
                print(row);
            }
            window.value = reply["value"].clone();
            if window.status == "error" {
                window.detail = reply["error"].clone();
                let mut out = finish("error", &watched);
                out["error"] = reply["error"].clone();
                print(out);
                return Ok(2);
            }
        }
        if watched.iter().all(|w| w.status == "done") {
            print(finish("done", &watched));
            return Ok(0);
        }
        if Instant::now() >= deadline {
            let missing = watched.iter().any(|w| w.status == "missing");
            let mut out = finish(if missing { "missing" } else { "unrun" }, &watched);
            if !missing {
                out["timeout"] = json!(a.timeout);
            } else if let Some(run) = run_of(&path) {
                out["run"] = json!(run);
                out["detail"] = json!("no run folder: the run has not started, or its folder went after its results were collected or its collection timeout ended");
            }
            print(out);
            return Ok(2);
        }
        if poked.elapsed() >= Duration::from_secs(a.poke) {
            poked = Instant::now();
            let idle = |w: &&Target| !watched.iter().any(|p| p.status != "done" && p.target.studio_id == w.studio_id);
            for window in tests.iter().flat_map(|t| &t.windows).filter(idle) {
                let _ = ask(&mut rpc, window, json!({"op": "ping"}));
            }
            for record in tests.iter().filter_map(|t| t.record.as_ref()) {
                renew(&recorded_lease(Lease::default(), Some(record)));
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Parses a window command. Leading words without a flag are window tags.
fn parse<T: Parser>(name: &str, args: &[OsString]) -> std::result::Result<T, i32> {
    let mut argv = vec![OsString::from(name)];
    let bare = args.iter().take_while(|a| !a.to_string_lossy().starts_with('-')).count();
    for tag in &args[..bare] {
        argv.extend([OsString::from("--tag"), tag.clone()]);
    }
    argv.extend_from_slice(&args[bare..]);
    T::try_parse_from(argv).map_err(|e| {
        let _ = e.print();
        if e.use_stderr() {
            2
        } else {
            0
        }
    })
}

/// `studio session <start|keepalive|network|end>`.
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
        "network" => match parse::<network::NetworkArgs>("studio session network", rest) {
            Ok(a) => network::run(a),
            Err(code) => Ok(code),
        },
        _ => {
            println!("usage: harness studio session start|keepalive|network|end --tag <tag> ...");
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
    fn a_studio_without_a_test_task_is_edit() {
        let app = "/Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio";
        let roles = |text: &str| -> Vec<String> { parse_ps(text).into_iter().map(|p| p.role).collect() };
        // Studio opened from the Dock, before and during a test.
        let alone = format!("27389 Wed Dec 23 13:39:54 2026 13:30:52 {app}\n");
        assert_eq!(roles(&alone), ["edit"]);
        let server = format!("59900 00:37 {app} -editpid 27389 -placeId 7 -task StartServer\n");
        assert_eq!(roles(&(alone + &server)), ["edit", "server"]);
        // A process that a test names as its Edit is Edit, whatever its own command line says.
        let named = format!("100 01:00 {app} -task StartServer\n101 00:37 {app} -editpid 100 -task StartClient\n");
        assert_eq!(roles(&named), ["edit", "client"]);
    }

    #[test]
    fn sizes_and_paths_parse() {
        assert_eq!(parse_size("1280x720").unwrap(), (1280, 720));
        assert!(parse_size("10x10").is_err());
        assert_eq!(instance_path(r#"["A","B.C"]"#).unwrap(), "A/B.C");
        assert_eq!(instance_path("A/LIVE.X").unwrap(), "A/LIVE.X");
    }
}
