//! Roblox Studio MCP client: spawns `StudioMCP`, calls its tools with per-call timeouts and
//! reconnects, reads scripts into an in-memory `SourceSet` in pages, and applies script batches
//! in one `execute_luau` commit.
use crate::source::{Scope, SourceCache, SourceEntry, SourceSet};
use crate::source_digest::{digest, valid_digest};
use anyhow::{anyhow, bail, ensure, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

pub mod screen;

pub(crate) const MCP_REMEDY: &str =
    "Restart Roblox Studio, open the project place, enable MCP, then retry.";
/// `execute_luau` cuts returns past 100,000 characters and appends this marker.
pub const TRUNCATED: &str = "... (truncated)";
const COMMON_LUAU: &str = include_str!("studio_link/common.luau");
const READ_LUAU: &str = include_str!("studio_link/read.luau");
const COMMIT_LUAU: &str = include_str!("studio_link/commit.luau");
const PROBE_LUAU: &str = include_str!("studio_link/probe.luau");
const PACKAGES_LUAU: &str = include_str!("studio_link/packages.luau");
const SCRIPT_CLASSES: [&str; 3] = ["Script", "LocalScript", "ModuleScript"];
/// The one non-script class a batch can create; its entry carries empty `new_text`.
pub const FOLDER_CLASS: &str = "Folder";

fn studio_mcp_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ROBLOX_STUDIO_MCP")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(path);
    }
    #[cfg(target_os = "windows")]
    {
        let versions = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Roblox/Versions");
        std::fs::read_dir(versions)
            .ok()?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let path = entry.path().join("StudioMCP.exe");
                if !path.is_file() {
                    return None;
                }
                Some((std::fs::metadata(&path).ok()?.modified().ok()?, path))
            })
            .max_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, path)| path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        Some(PathBuf::from(
            "/Applications/RobloxStudio.app/Contents/MacOS/StudioMCP",
        ))
    }
}

/// Size limits for paged reads and batch writes, in encoded bytes.
#[derive(Clone, Copy, Debug)]
pub struct LinkLimits {
    /// Budget for one read page's JSON; stays under the 100,000-character return cap.
    pub page_bytes: usize,
    /// Largest `execute_luau` code string sent in one call.
    pub call_bytes: usize,
    /// Text bytes per staging call when a batch exceeds `call_bytes`.
    pub stage_bytes: usize,
}

impl Default for LinkLimits {
    fn default() -> Self {
        Self {
            page_bytes: 96 * 1024 - 1024,
            call_bytes: 7 * 1024 * 1024,
            stage_bytes: 1024 * 1024,
        }
    }
}

/// One script change: replace the text of the script at `instance_path`, whose current text
/// must have `expected_digest`, or create it when `create` is set.
#[derive(Clone, PartialEq, Eq)]
pub struct BatchEntry {
    pub instance_path: String,
    pub expected_digest: Option<String>,
    pub new_text: String,
    pub create: Option<Create>,
}

/// A new script or Folder named by the last segment of its `instance_path`, under `parent`.
/// `parent` may be an earlier create in the same batch. A Folder entry has empty `new_text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Create {
    pub class_name: String,
    /// Escaped instance path of the parent; the entry's path must be `parent/<name>`.
    pub parent: String,
}

/// An attribute value a batch can set: the JSON-representable attribute types.
#[derive(Clone, Debug, PartialEq)]
pub enum AttributeValue {
    Bool(bool),
    String(String),
    Number(f64),
}

/// Sets one attribute on an existing instance or on one the same batch creates. Applied after
/// every entry, inside the same commit and rollback.
#[derive(Clone, Debug, PartialEq)]
pub struct SetAttribute {
    pub instance_path: String,
    pub name: String,
    pub value: AttributeValue,
}

/// Removes attribute `names` from `root` and its descendants. Applied after entries and
/// attribute sets, inside the same commit and rollback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveAttributes {
    pub root: String,
    pub names: Vec<String>,
}

/// One probed instance: `status` is `present`, `missing` or `ambiguous`; `attributes` holds the
/// probed harness attributes that are set.
#[derive(Clone, Debug, PartialEq)]
pub struct InstanceProbe {
    pub instance_path: String,
    pub status: String,
    pub class_name: Option<String>,
    pub attributes: BTreeMap<String, Value>,
}

impl InstanceProbe {
    pub fn present(&self) -> bool {
        self.status == "present"
    }
}

/// The Edit datamodel's PlaceId and each probed path, in request order.
#[derive(Clone, Debug, PartialEq)]
pub struct ProbeResult {
    pub place_id: u64,
    pub entries: Vec<InstanceProbe>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchStatus {
    /// Every entry was written and read back.
    Committed,
    /// A check failed before any write; nothing changed.
    Refused,
    /// A write failed and every applied entry was restored.
    RolledBack,
    /// A write failed and at least one entry could not be restored.
    RollbackFailed,
    /// The commit call failed in transport; `entries` hold digests read back afterwards.
    Unknown,
}

/// Per-entry result: `status` is a Studio-side state such as `written`, `created`,
/// `digest-mismatch`, `restored`, `restore-failed`, `untouched` or `present`. Attribute sets
/// follow the entries, in order, with states such as `attribute-set` or `restored`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryOutcome {
    pub instance_path: String,
    pub status: String,
    pub digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchResult {
    pub status: BatchStatus,
    pub reason: Option<String>,
    pub entries: Vec<EntryOutcome>,
}

fn spawn(argv: &[String]) -> Result<(Child, mpsc::Receiver<String>)> {
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| {
            anyhow!("studiomcp-spawn-failed: Install or repair Roblox Studio, then retry.")
        })?;
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(line) => {
                    if tx.send(line).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    Ok((child, rx))
}

fn stop(child: &mut Child, grace: Duration) {
    child.stdin.take();
    let end = Instant::now() + grace;
    while Instant::now() < end {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Whether an error came from the transport (timeout or lost process), not from a tool.
pub fn is_transport_error(error: &anyhow::Error) -> bool {
    let text = error.to_string();
    text.starts_with("studiomcp-timeout") || text.starts_with("studiomcp-unreachable")
}

/// A connector's refusal without the script names and lines of its own plugin, with the reason
/// when it lost the window. The line of the caller's Luau stays; that of a harness error does not.
fn tool_error(text: &str) -> String {
    let mut rest = text;
    while let Some((_, tail)) =
        rest.strip_prefix("sabuiltin_Assistant").and_then(|tail| tail.split_once(": "))
    {
        rest = tail;
    }
    let own = rest.strip_prefix("AssistantCommand:").and_then(|tail| tail.split_once(": "));
    if let Some((_, tail)) = own.filter(|(_, tail)| tail.starts_with("studio-")) {
        rest = tail;
    }
    if rest.starts_with("Place is not open") || rest.starts_with("Target is closed") {
        return format!("{rest}: the window closed or its playtest ended; list the open windows and retry");
    }
    rest.to_string()
}

pub struct StudioRpc {
    argv: Vec<String>,
    child: Child,
    lines: mpsc::Receiver<String>,
    id: u64,
    timeout: Duration,
    active: Option<String>,
    datamodel: String,
    limits: LinkLimits,
}

/// Refuses a `list_studios` entry that must not take writes or saves (D9): a place opened from
/// a local file, whose scripts then live on disk, or one not saved to Roblox.
pub fn check_writable(entry: &Value) -> Result<()> {
    if let Some(file) = entry["file"].as_str().filter(|f| !f.is_empty()) {
        bail!(
            "local-place: {file} is a local file; writes and saves need the cloud-saved place, so open it from Roblox and retry"
        )
    }
    if entry["persisted_to_cloud"] == false {
        bail!("unsaved-place: the place is not saved to Roblox; publish it, then retry")
    }
    Ok(())
}

impl StudioRpc {
    /// Spawns `cmd` (default: the installed StudioMCP); `timeout` bounds each call in seconds.
    pub fn new(cmd: Option<&str>, timeout: u64) -> Result<Self> {
        let default = studio_mcp_path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let cmd = cmd.unwrap_or(&default);
        let argv = if Path::new(cmd).exists() {
            vec![cmd.to_string()]
        } else {
            shell_words::split(cmd)?
        };
        if argv.is_empty() || !Path::new(&argv[0]).exists() {
            bail!("studiomcp-absent: Install or repair Roblox Studio, then retry.")
        }
        let (child, lines) = spawn(&argv)?;
        let mut rpc = Self {
            argv,
            child,
            lines,
            id: 0,
            timeout: Duration::from_secs(timeout),
            active: None,
            datamodel: "Edit".into(),
            limits: LinkLimits::default(),
        };
        rpc.handshake()?;
        Ok(rpc)
    }

    fn handshake(&mut self) -> Result<()> {
        self.request("initialize",json!({"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"harness","version":"1.0"}}))?;
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
    }

    /// Kills the StudioMCP process and starts a new one; Studio state, including `shared`,
    /// survives.
    pub fn reconnect(&mut self) -> Result<()> {
        stop(&mut self.child, Duration::ZERO);
        let (child, lines) = spawn(&self.argv)?;
        self.child = child;
        self.lines = lines;
        self.handshake()
    }

    /// Sends later calls to this Studio unless a call names another.
    pub fn set_target(&mut self, studio_id: &str) {
        self.active = Some(studio_id.to_string());
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// Datamodel for reads: `Edit`, `Server` or `Client`. Writes always use `Edit`.
    pub fn set_datamodel(&mut self, datamodel: &str) {
        self.datamodel = datamodel.to_string();
    }

    pub fn set_limits(&mut self, limits: LinkLimits) {
        self.limits = limits;
    }

    fn send(&mut self, msg: Value) -> Result<()> {
        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or_else(|| anyhow!("studiomcp-unreachable: {MCP_REMEDY}"))?;
        writeln!(stdin, "{msg}")
            .and_then(|_| stdin.flush())
            .map_err(|_| anyhow!("studiomcp-unreachable: {MCP_REMEDY}"))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        let id = self.id;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let deadline = Instant::now() + self.timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                bail!("studiomcp-timeout: {MCP_REMEDY}")
            }
            let line = match self.lines.recv_timeout(remaining) {
                Ok(l) => l,
                Err(mpsc::RecvTimeoutError::Timeout) => bail!("studiomcp-timeout: {MCP_REMEDY}"),
                Err(_) => bail!("studiomcp-unreachable: {MCP_REMEDY}"),
            };
            if let Ok(v) = serde_json::from_str::<Value>(&line) {
                if v["id"].as_u64() == Some(id) {
                    if !v["error"].is_null() {
                        bail!(
                            "studiomcp-error: {}",
                            v["error"]["message"].as_str().unwrap_or("unknown error")
                        )
                    }
                    return Ok(v["result"].clone());
                }
            }
        }
    }

    pub fn call(
        &mut self,
        name: &str,
        mut arguments: Value,
        studio_id: Option<&str>,
    ) -> Result<String> {
        let selected = studio_id.or(self.active.as_deref());
        if name != "list_roblox_studios" {
            if let Some(id) = selected {
                arguments["studio_id"] = json!(id)
            }
        }
        let result = self.request("tools/call", json!({"name":name,"arguments":arguments}))?;
        let text = result["content"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter(|v| v["type"] == "text")
                    .filter_map(|v| v["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if result["isError"].as_bool().unwrap_or(false) {
            bail!(
                "studiomcp-tool-error: {}",
                if text.is_empty() { name.to_string() } else { tool_error(&text) }
            )
        }
        Ok(text)
    }

    /// `call`, reconnecting and retrying once after a transport error. Use only for calls that
    /// are safe to repeat.
    pub fn call_retrying(&mut self, name: &str, arguments: Value) -> Result<String> {
        match self.call(name, arguments.clone(), None) {
            Err(e) if is_transport_error(&e) => {
                self.reconnect()?;
                self.call(name, arguments, None)
            }
            other => other,
        }
    }

    pub fn list_studios(&mut self) -> Result<Vec<Value>> {
        let raw = self.call("list_roblox_studios", json!({}), None)?;
        let mut result = Vec::new();
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            let data = if v.is_array() { &v } else { &v["studios"] };
            if let Some(a) = data.as_array() {
                for s in a {
                    let id = s["id"]
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| s["id"].to_string());
                    result.push(json!({"id":id,"name":s["name"],"active":s["active"].as_bool().unwrap_or(false),"mode":s["mode"],"place_id":s["placeId"],"universe_id":s["universeId"],"file":s["file"],"persisted_to_cloud":s["persistedToCloud"]}));
                }
            }
        }
        if result.is_empty() {
            let re = regex::Regex::new(r"(\d{6,})\s+(\S[^\n]*)").unwrap();
            for c in re.captures_iter(&raw) {
                result.push(json!({"id":&c[1],"name":c[2].trim(),"active":false}));
            }
        }
        Ok(result)
    }

    pub fn read_place_identity(&mut self, id: &str) -> Result<Value> {
        let code="local h = game:GetService(\"HttpService\") return h:JSONEncode({place_id = game.PlaceId, universe_id = game.GameId, name = game.Name})";
        let raw = self.call(
            "execute_luau",
            json!({"code":code,"datamodel_type":"Edit"}),
            Some(id),
        )?;
        let v: Value = serde_json::from_str(raw.trim()).map_err(|_| {
            anyhow!("no-place: Open the project place in Roblox Studio, then retry.")
        })?;
        if v["place_id"].as_u64().is_none()
            || v["universe_id"].as_u64().is_none()
            || v["name"].as_str().is_none()
        {
            bail!("no-place: Open the project place in Roblox Studio, then retry.")
        }
        Ok(v)
    }

    /// The place guard of every Studio write: refuses unless the target Studio (`studio_id`,
    /// else the one set by `set_target` or `select`) is in the Studio list and `check_writable`
    /// passes. Without a target, the only listed Studio or the active one is the target.
    pub fn ensure_writable(&mut self, studio_id: Option<&str>) -> Result<()> {
        let wanted = studio_id
            .map(str::to_string)
            .or_else(|| self.active.clone());
        let studios = self.list_studios()?;
        let entry = match &wanted {
            Some(id) => studios.iter().find(|s| s["id"] == id.as_str()),
            None if studios.len() == 1 => studios.first(),
            None => studios.iter().find(|s| s["active"] == true),
        };
        let Some(entry) = entry else {
            bail!("unknown-studio: the write target is not in the Studio list; open the place in Studio and pass its studio_id")
        };
        check_writable(entry)
    }

    /// Runs `code` in stopped Edit of `studio_id` after `ensure_writable`: the path for
    /// writes that are not script batches, such as package transfers.
    pub fn execute_write(&mut self, code: &str, studio_id: &str) -> Result<String> {
        self.ensure_writable(Some(studio_id))?;
        self.call(
            "execute_luau",
            json!({"code": code, "datamodel_type": "Edit"}),
            Some(studio_id),
        )
    }

    pub(crate) fn select(&mut self, wanted: &BTreeSet<u64>) -> Result<(String, u64)> {
        let deadline = Instant::now() + self.timeout.min(Duration::from_secs(5));
        let studios = loop {
            let s = self.list_studios()?;
            if !s.is_empty() {
                break s;
            }
            if Instant::now() >= deadline {
                bail!("no-studio: Open the project place and enable MCP in Roblox Studio Assistant Settings, then retry.")
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let mut found = Vec::new();
        let mut seen = Vec::new();
        for s in studios {
            let id = s["id"].as_str().unwrap_or("").to_string();
            if let Ok(raw) = self.call(
                "execute_luau",
                json!({"code":"return game.PlaceId","datamodel_type":"Edit"}),
                Some(&id),
            ) {
                if let Ok(pid) = raw.trim().parse::<u64>() {
                    seen.push(pid);
                    if pid > 0 && (wanted.is_empty() || wanted.contains(&pid)) {
                        found.push((id, pid));
                    }
                }
            }
        }
        if found.len() > 1 {
            bail!("ambiguous-studio: Close other Roblox Studio places, keep the project place open, then retry.")
        }
        if let Some((id, pid)) = found.pop() {
            let confirm = self.call(
                "execute_luau",
                json!({"code":"return game.PlaceId","datamodel_type":"Edit"}),
                Some(&id),
            )?;
            if confirm.trim().parse::<u64>().ok() != Some(pid) {
                bail!("wrong-place: Open the project place in Roblox Studio, then retry.")
            }
            self.active = Some(id.clone());
            return Ok((id, pid));
        }
        if !seen.is_empty() && seen.iter().all(|p| *p == 0) {
            bail!("unpublished-place: Publish the project place in Roblox Studio, then retry.")
        }
        bail!("wrong-place: Open the project place in Roblox Studio, then retry.")
    }

    /// Runs one link program with `request`; `retry` repeats it once after a transport error.
    fn exec(
        &mut self,
        program: &str,
        request: &Value,
        datamodel: &str,
        retry: bool,
    ) -> Result<Value> {
        let arguments =
            json!({"code": luau_request(program, request), "datamodel_type": datamodel});
        let text = if retry {
            self.call_retrying("execute_luau", arguments)?
        } else {
            self.call("execute_luau", arguments, None)?
        };
        decode_reply(&text)
    }

    fn read_exec(&mut self, request: Value) -> Result<Value> {
        let datamodel = self.datamodel.clone();
        self.exec(READ_LUAU, &request, &datamodel, true)
    }

    /// Reads every script in `scope` into memory. Texts already in `cache` (by digest) are
    /// not fetched again; fetched texts are added to it. The Studio slot is cleared on return.
    pub fn read_sources(&mut self, scope: &Scope, cache: &mut SourceCache) -> Result<SourceSet> {
        Ok(self.read_texts(scope, cache, false)?.set)
    }

    /// `read_sources` for the text the script editor shows: an open draft where one differs from
    /// the stored source. Scripts whose text is not UTF-8 are left out.
    pub fn read_editor(&mut self, scope: &Scope, cache: &mut SourceCache) -> Result<EditorRead> {
        self.read_texts(scope, cache, true)
    }

    fn read_texts(
        &mut self,
        scope: &Scope,
        cache: &mut SourceCache,
        editor: bool,
    ) -> Result<EditorRead> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let result = self.read_slot(&id, scope, cache, editor);
        let cleared = self.read_exec(json!({"op": "clear", "id": id}));
        let read = result?;
        cleared?;
        Ok(read)
    }

    /// Current digests of the scripts at each escaped instance path, without fetching any text.
    /// A path that names several same-named scripts lists each digest; one that names no script
    /// maps to an empty list. Up to 128 paths go in each read call.
    pub fn read_digests(&mut self, paths: &[String]) -> Result<BTreeMap<String, Vec<String>>> {
        self.digest_rows(paths, false)
    }

    /// `read_digests` over the text each script's editor shows, uncommitted drafts included.
    pub fn read_editor_digests(
        &mut self,
        paths: &[String],
    ) -> Result<BTreeMap<String, Vec<String>>> {
        self.digest_rows(paths, true)
    }

    fn digest_rows(
        &mut self,
        paths: &[String],
        editor: bool,
    ) -> Result<BTreeMap<String, Vec<String>>> {
        let wanted: Vec<&String> = paths.iter().collect::<BTreeSet<_>>().into_iter().collect();
        let mut out = BTreeMap::new();
        for chunk in wanted.chunks(128) {
            let reply = self.read_exec(json!({"op": "digests", "paths": chunk, "editor": editor}))?;
            for row in reply["paths"].as_array().into_iter().flatten() {
                let (Some(path), Some(found)) = (row[0].as_str(), row[1].as_array()) else {
                    bail!("studio-read-unparseable: malformed digest row")
                };
                let digests = found
                    .iter()
                    .map(|d| match d.as_str() {
                        Some(d) if valid_digest(d) => Ok(d.to_string()),
                        _ => bail!("studio-read-unparseable: bad digest for {path}"),
                    })
                    .collect::<Result<Vec<_>>>()?;
                out.insert(path.to_string(), digests);
            }
            for path in chunk {
                ensure!(
                    out.contains_key(path.as_str()),
                    "studio-read-incomplete: no digest row for {path}"
                );
            }
        }
        Ok(out)
    }

    fn read_slot(
        &mut self,
        id: &str,
        scope: &Scope,
        cache: &mut SourceCache,
        editor: bool,
    ) -> Result<EditorRead> {
        let budget = self.limits.page_bytes;
        let start = self.read_exec(
            json!({"op": "start", "id": id, "roots": scope.roots(), "editor": editor}),
        )?;
        let place_id = start["place_id"]
            .as_u64()
            .ok_or_else(|| anyhow!("studio-read-unparseable: start returned no place_id"))?;
        let count = start["count"]
            .as_u64()
            .ok_or_else(|| anyhow!("studio-read-unparseable: start returned no count"))?
            as usize;
        let mut rows = Vec::with_capacity(count);
        let mut offset = 0u64;
        loop {
            let page = self
                .read_exec(json!({"op": "index", "id": id, "offset": offset, "budget": budget}))?;
            for row in page["rows"].as_array().into_iter().flatten() {
                rows.push(IndexRow::parse(row)?);
            }
            match page["next"].as_u64() {
                Some(next) if next > offset => offset = next,
                Some(_) => bail!("studio-read-stalled: index page made no progress"),
                None => break,
            }
        }
        ensure!(
            rows.len() == count,
            "studio-read-incomplete: index has {} of {count} rows",
            rows.len()
        );
        let (rows, broken): (Vec<IndexRow>, Vec<IndexRow>) = rows.into_iter().partition(|r| r.utf8);
        if !editor && !broken.is_empty() {
            let paths: Vec<&str> = broken.iter().map(|r| r.path.as_str()).collect();
            bail!("studio-read-invalid-utf8: {}", paths.join(", "))
        }
        let drafts = rows
            .iter()
            .filter_map(|r| Some((r.path.clone(), r.stored.clone()?)))
            .collect();
        let wanted: Vec<&str> = rows
            .iter()
            .map(|r| r.digest.as_str())
            .filter(|d| !cache.contains(d))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if !wanted.is_empty() {
            self.read_exec(json!({"op": "want", "id": id, "digests": wanted}))?;
            let mut texts: BTreeMap<String, String> = BTreeMap::new();
            let mut cursor = (1u64, 0u64);
            loop {
                let page = self.read_exec(json!({"op": "texts", "id": id, "cursor": [cursor.0, cursor.1], "budget": budget}))?;
                for item in page["items"].as_array().into_iter().flatten() {
                    let (Some(key), Some(at), Some(chunk)) =
                        (item[0].as_str(), item[1].as_u64(), item[2].as_str())
                    else {
                        bail!("studio-read-unparseable: malformed text item")
                    };
                    let text = texts.entry(key.to_string()).or_default();
                    ensure!(
                        text.len() as u64 == at,
                        "studio-read-gap: {key} chunk at {at} after {} bytes",
                        text.len()
                    );
                    text.push_str(chunk);
                }
                match (page["next"][0].as_u64(), page["next"][1].as_u64()) {
                    (Some(i), Some(o)) if (i, o) > cursor => cursor = (i, o),
                    (Some(_), Some(_)) => bail!("studio-read-stalled: text page made no progress"),
                    _ if page["next"].is_null() => break,
                    _ => bail!("studio-read-unparseable: malformed text cursor"),
                }
            }
            for key in wanted {
                let text = texts
                    .remove(key)
                    .ok_or_else(|| anyhow!("studio-read-incomplete: no text for {key}"))?;
                let got = cache.insert(&text);
                ensure!(
                    got == key,
                    "studio-read-corrupt: text for {key} hashes to {got}"
                );
            }
        }
        let entries = rows
            .into_iter()
            .map(|r| {
                let text = cache
                    .get(&r.digest)
                    .ok_or_else(|| anyhow!("studio-read-incomplete: no text for {}", r.digest))?;
                Ok(SourceEntry {
                    instance_path: r.path,
                    class_name: r.class,
                    run_context: r.run_context,
                    digest: r.digest,
                    text,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(EditorRead {
            set: SourceSet { place_id, entries },
            drafts,
        })
    }

    /// Applies `batch` in one stopped-Edit commit call. Studio checks every expected digest
    /// first, writes through `ScriptEditorService:UpdateSourceAsync`, reads each script back and
    /// restores every original in the same call on any failure. Text past `call_bytes` is staged
    /// in `shared` first. A commit lost in transport returns `Unknown` with read-back digests.
    pub fn apply_batch(&mut self, batch: &[BatchEntry]) -> Result<BatchResult> {
        self.apply_batch_with_attributes(batch, &[])
    }

    /// `apply_batch` plus attribute sets, applied after the entries in the same commit call and
    /// restored with them on any failure. Their outcomes follow the entries' outcomes.
    pub fn apply_batch_with_attributes(
        &mut self,
        batch: &[BatchEntry],
        attributes: &[SetAttribute],
    ) -> Result<BatchResult> {
        self.apply_commit(batch, attributes, &[])
    }

    /// Removes attribute names under roots in one commit, restoring every removed value on any
    /// failure. Subtrees whose root has `HarnessBackup=true` are left alone.
    pub fn remove_attributes(&mut self, removals: &[RemoveAttributes]) -> Result<BatchResult> {
        ensure!(!removals.is_empty(), "batch-invalid: no attribute removals");
        for removal in removals {
            ensure!(
                !removal.root.is_empty() && removal.root.split('/').all(|s| !s.is_empty()),
                "batch-invalid: bad removal root {:?}",
                removal.root
            );
            ensure!(
                !removal.names.is_empty()
                    && removal.names.iter().all(|n| !n.is_empty() && n.len() <= 100),
                "batch-invalid: removal under {} names no attributes",
                removal.root
            );
        }
        self.apply_commit(&[], &[], removals)
    }

    fn apply_commit(
        &mut self,
        batch: &[BatchEntry],
        attributes: &[SetAttribute],
        removals: &[RemoveAttributes],
    ) -> Result<BatchResult> {
        if (attributes.is_empty() && removals.is_empty()) || !batch.is_empty() {
            validate_batch(batch)?;
        }
        validate_attributes(attributes)?;
        self.ensure_writable(None)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let mut entries: Vec<Value> = batch.iter().map(entry_request).collect();
        let sets: Vec<Value> = attributes.iter().map(attribute_request).collect();
        let commit = |entries: &[Value]| {
            let mut request = json!({"op": "commit", "id": id, "entries": entries});
            if !sets.is_empty() {
                request["attributes"] = json!(sets);
            }
            if !removals.is_empty() {
                request["removals"] = json!(removals
                    .iter()
                    .map(|r| json!({"path": r.root, "names": r.names}))
                    .collect::<Vec<_>>());
            }
            request
        };
        let mut request = commit(&entries);
        if luau_request(COMMIT_LUAU, &request).len() > self.limits.call_bytes {
            if let Err(e) = self.stage(&id, batch, &mut entries) {
                let _ = self.exec(COMMIT_LUAU, &json!({"op": "clear", "id": id}), "Edit", true);
                return Err(e);
            }
            request = commit(&entries);
        }
        match self.exec(COMMIT_LUAU, &request, "Edit", false) {
            Ok(reply) => parse_batch(&reply),
            Err(e)
                if is_transport_error(&e) || e.to_string().starts_with("studiomcp-tool-error") =>
            {
                if is_transport_error(&e) {
                    self.reconnect()?;
                }
                let _ = self.exec(COMMIT_LUAU, &json!({"op": "clear", "id": id}), "Edit", true);
                let paths: Vec<&str> = batch.iter().map(|e| e.instance_path.as_str()).collect();
                let back = self.exec(
                    COMMIT_LUAU,
                    &json!({"op": "readback", "paths": paths}),
                    "Edit",
                    true,
                )?;
                let mut result = parse_batch(&back)?;
                result.status = BatchStatus::Unknown;
                result.reason = Some(e.to_string());
                Ok(result)
            }
            Err(e) => Err(e),
        }
    }

    fn stage(&mut self, id: &str, batch: &[BatchEntry], entries: &mut [Value]) -> Result<()> {
        let size = self.limits.stage_bytes.max(4);
        for (key, (entry, request)) in batch.iter().zip(entries.iter_mut()).enumerate() {
            if is_folder(entry) {
                continue;
            }
            let key = key.to_string();
            for (index, chunk) in split_at_chars(&entry.new_text, size)
                .into_iter()
                .enumerate()
            {
                self.exec(
                    COMMIT_LUAU,
                    &json!({"op": "stage", "id": id, "key": key, "index": index + 1, "chunk": chunk}),
                    "Edit",
                    true,
                )?;
            }
            let object = request.as_object_mut().unwrap();
            object.remove("text");
            object.insert("staged".into(), json!(key));
        }
        Ok(())
    }
}

impl StudioRpc {
    /// Reports the class and harness attributes (`HarnessManaged`, `HarnessPlace`,
    /// `HarnessPackage`) of each escaped instance path in the Edit datamodel, plus its PlaceId,
    /// in one read-only call. No script text is read.
    pub fn probe_instances(&mut self, paths: &[String]) -> Result<ProbeResult> {
        let reply = self.exec(PROBE_LUAU, &json!({"paths": paths}), "Edit", true)?;
        let place_id = reply["place_id"]
            .as_u64()
            .ok_or_else(|| anyhow!("studio-probe-unparseable: no place_id"))?;
        let entries = reply["entries"]
            .as_array()
            .ok_or_else(|| anyhow!("studio-probe-unparseable: no entries"))?
            .iter()
            .map(|e| {
                Ok(InstanceProbe {
                    instance_path: e["path"]
                        .as_str()
                        .ok_or_else(|| anyhow!("studio-probe-unparseable: entry without path"))?
                        .to_string(),
                    status: e["status"].as_str().unwrap_or("unknown").to_string(),
                    class_name: e["class"].as_str().map(str::to_string),
                    attributes: e["attributes"]
                        .as_object()
                        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                        .unwrap_or_default(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            entries.len() == paths.len(),
            "studio-probe-incomplete: {} of {} paths",
            entries.len(),
            paths.len()
        );
        Ok(ProbeResult { place_id, entries })
    }
}

/// The `PackageLink` under a package root: `raw_id` is `PackageId` as Studio returns it
/// (`rbxassetid://<n>`), `package_id` its trailing number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageLinkInfo {
    pub raw_id: Option<String>,
    pub package_id: Option<u64>,
    pub version: Option<u64>,
}

/// One probed package root. `status` is `present`, `missing` or `ambiguous`; the other fields
/// are set for a present root. `digest` hashes the sorted `<path>\t<script digest>\n` lines of
/// the root's scripts (see `content_digest`); `place_code` lists up to 20 place-specific
/// instances under it and `place_code_count` counts all of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageRoot {
    pub path: String,
    pub status: String,
    pub class_name: Option<String>,
    pub link: Option<PackageLinkInfo>,
    pub scripts: u64,
    pub digest: Option<String>,
    pub place_code: Vec<String>,
    pub place_code_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageProbe {
    pub place_id: u64,
    pub roots: Vec<PackageRoot>,
}

/// The content digest a package probe computes: the source digest of the sorted
/// `<instance path>\t<script digest>\n` lines. It holds no source.
pub fn content_digest(pairs: &[(String, String)]) -> String {
    let mut lines: Vec<String> = pairs.iter().map(|(p, d)| format!("{p}\t{d}")).collect();
    lines.sort();
    let listing: String = lines.iter().map(|l| format!("{l}\n")).collect();
    digest(listing.as_bytes())
}

fn package_id(raw: &str) -> Option<u64> {
    let digits: String = raw
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok().filter(|id| *id > 0)
}

impl StudioRpc {
    /// Reads each package root's `PackageLink` (`PackageId`, `VersionNumber`), script count,
    /// content digest and place-specific instances in the Edit datamodel, in one read-only call.
    /// `place_names` match descendants anywhere under a root; `place_children` maps a root to
    /// names that match its direct children. No script text is returned.
    pub fn probe_packages(
        &mut self,
        roots: &[String],
        place_names: &[String],
        place_children: &BTreeMap<String, Vec<String>>,
    ) -> Result<PackageProbe> {
        let request =
            json!({"roots": roots, "place_names": place_names, "place_children": place_children});
        let reply = self.exec(PACKAGES_LUAU, &request, "Edit", true)?;
        let place_id = reply["place_id"]
            .as_u64()
            .ok_or_else(|| anyhow!("studio-probe-unparseable: no place_id"))?;
        let rows = reply["roots"]
            .as_array()
            .ok_or_else(|| anyhow!("studio-probe-unparseable: no roots"))?
            .iter()
            .map(|r| {
                let path = r["path"]
                    .as_str()
                    .ok_or_else(|| anyhow!("studio-probe-unparseable: root without path"))?;
                let digest = r["digest"].as_str().map(str::to_string);
                if let Some(d) = &digest {
                    ensure!(
                        valid_digest(d),
                        "studio-probe-unparseable: bad digest for {path}"
                    );
                }
                let link = r["link"].as_object().map(|l| {
                    let raw_id = l.get("id").and_then(Value::as_str).map(str::to_string);
                    PackageLinkInfo {
                        package_id: raw_id.as_deref().and_then(package_id),
                        raw_id,
                        version: l.get("version").and_then(Value::as_u64),
                    }
                });
                Ok(PackageRoot {
                    path: path.to_string(),
                    status: r["status"].as_str().unwrap_or("unknown").to_string(),
                    class_name: r["class"].as_str().map(str::to_string),
                    link,
                    scripts: r["scripts"].as_u64().unwrap_or(0),
                    digest,
                    place_code: r["place_code"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect(),
                    place_code_count: r["place_code_count"].as_u64().unwrap_or(0),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            rows.len() == roots.len()
                && rows.iter().zip(roots).all(|(row, root)| &row.path == root),
            "studio-probe-incomplete: {} of {} package roots",
            rows.len(),
            roots.len()
        );
        Ok(PackageProbe {
            place_id,
            roots: rows,
        })
    }
}

impl Drop for StudioRpc {
    fn drop(&mut self) {
        stop(&mut self.child, Duration::from_secs(5));
    }
}

/// Scripts as the script editor shows them.
pub struct EditorRead {
    pub set: SourceSet,
    /// Stored source digest of each script whose text is an open draft.
    pub drafts: BTreeMap<String, String>,
}

struct IndexRow {
    path: String,
    class: String,
    run_context: Option<String>,
    digest: String,
    utf8: bool,
    /// Digest of the stored source when `digest` is a draft's.
    stored: Option<String>,
}

impl IndexRow {
    fn parse(row: &Value) -> Result<Self> {
        let (Some(path), Some(class), Some(digest), Some(utf8)) = (
            row[0].as_str(),
            row[1].as_str(),
            row[3].as_str(),
            row[4].as_bool(),
        ) else {
            bail!("studio-read-unparseable: malformed index row")
        };
        ensure!(
            valid_digest(digest),
            "studio-read-unparseable: bad digest {digest}"
        );
        Ok(Self {
            path: path.into(),
            class: class.into(),
            run_context: row[2].as_str().map(str::to_string),
            digest: digest.into(),
            utf8,
            stored: row[5].as_str().map(str::to_string),
        })
    }
}

/// Code for one link call: the request as a JSON long string, the shared helpers, then
/// `program`.
pub(crate) fn luau_request(program: &str, request: &Value) -> String {
    let json = request.to_string();
    let mut level = String::new();
    while json.contains(&format!("]{level}]")) {
        level.push('=');
    }
    format!("local RequestJson = [{level}[{json}]{level}]\n{COMMON_LUAU}\n{program}")
}

/// The JSON a link program returned between its `<<HR` and `HR>>` markers. A return cut by the
/// `execute_luau` cap is an error, never partial data.
pub(crate) fn decode_reply(text: &str) -> Result<Value> {
    if text.trim_end().ends_with(TRUNCATED) {
        bail!("studio-return-truncated: execute_luau cut a {}-character return; lower the page budget", text.len())
    }
    let start = text
        .find("<<HR\n")
        .ok_or_else(|| anyhow!("studio-reply-unparseable: start marker missing"))?;
    let end = text
        .rfind("\nHR>>")
        .filter(|end| *end >= start + 5)
        .ok_or_else(|| anyhow!("studio-reply-unparseable: end marker missing"))?;
    serde_json::from_str(&text[start + 5..end])
        .map_err(|e| anyhow!("studio-reply-unparseable: {e}"))
}

fn unescape_segment(segment: &str) -> Result<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = segment
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(|| anyhow!("batch-invalid: bad escape in {segment}"))?;
            out.push(hex);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| anyhow!("batch-invalid: {segment} is not UTF-8"))
}

fn is_folder(entry: &BatchEntry) -> bool {
    entry
        .create
        .as_ref()
        .is_some_and(|c| c.class_name == FOLDER_CLASS)
}

fn validate_attributes(attributes: &[SetAttribute]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for set in attributes {
        let path = &set.instance_path;
        ensure!(
            !path.is_empty() && path.split('/').all(|s| !s.is_empty()),
            "batch-invalid: bad attribute path {path:?}"
        );
        let name = &set.name;
        ensure!(
            !name.is_empty()
                && name.len() <= 100
                && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !name.starts_with("RBX"),
            "batch-invalid: bad attribute name {name:?}"
        );
        if let AttributeValue::Number(n) = set.value {
            ensure!(n.is_finite(), "batch-invalid: attribute {name} is not finite");
        }
        ensure!(
            seen.insert((path.as_str(), name.as_str())),
            "batch-invalid: attribute {name} on {path} appears twice"
        );
    }
    Ok(())
}

fn attribute_request(set: &SetAttribute) -> Value {
    let value = match &set.value {
        AttributeValue::Bool(b) => json!(b),
        AttributeValue::String(s) => json!(s),
        AttributeValue::Number(n) => json!(n),
    };
    json!({"path": set.instance_path, "name": set.name, "value": value})
}

fn validate_batch(batch: &[BatchEntry]) -> Result<()> {
    ensure!(!batch.is_empty(), "batch-invalid: empty batch");
    let mut paths = BTreeSet::new();
    let all: BTreeSet<&str> = batch.iter().map(|e| e.instance_path.as_str()).collect();
    for entry in batch {
        let path = &entry.instance_path;
        ensure!(
            !path.is_empty() && path.split('/').all(|s| !s.is_empty()),
            "batch-invalid: bad instance path {path:?}"
        );
        ensure!(
            paths.insert(path.as_str()),
            "batch-invalid: {path} appears twice"
        );
        match &entry.create {
            Some(create) => {
                ensure!(
                    entry.expected_digest.is_none(),
                    "batch-invalid: create {path} takes no expected digest"
                );
                ensure!(
                    SCRIPT_CLASSES.contains(&create.class_name.as_str())
                        || create.class_name == FOLDER_CLASS,
                    "batch-invalid: {} is not Script, LocalScript, ModuleScript or Folder",
                    create.class_name
                );
                ensure!(
                    create.class_name != FOLDER_CLASS || entry.new_text.is_empty(),
                    "batch-invalid: Folder {path} takes no text"
                );
                ensure!(
                    !all.contains(create.parent.as_str()) || paths.contains(create.parent.as_str()),
                    "batch-invalid: {path} comes before its parent {}",
                    create.parent
                );
                let name = path
                    .strip_prefix(&create.parent)
                    .and_then(|rest| rest.strip_prefix('/'))
                    .filter(|name| !name.contains('/'));
                ensure!(
                    !create.parent.is_empty() && name.is_some(),
                    "batch-invalid: {path} is not a child of {}",
                    create.parent
                );
            }
            None => ensure!(
                entry.expected_digest.as_deref().is_some_and(valid_digest),
                "batch-invalid: {path} needs the expected digest of its current text"
            ),
        }
    }
    Ok(())
}

fn entry_request(entry: &BatchEntry) -> Value {
    let mut out = json!({
        "path": entry.instance_path,
        "expected": entry.expected_digest,
        "digest": digest(entry.new_text.as_bytes()),
        "text": entry.new_text,
    });
    if let Some(create) = &entry.create {
        let name = entry.instance_path.rsplit('/').next().unwrap_or_default();
        out["create"] = json!({
            "class": create.class_name,
            "parent": create.parent,
            "name": unescape_segment(name).unwrap_or_default(),
        });
    }
    out
}

fn split_at_chars(text: &str, size: usize) -> Vec<&str> {
    if text.is_empty() {
        return vec![""];
    }
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut end = size.min(rest.len());
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        if end == 0 {
            end = rest.chars().next().map_or(rest.len(), char::len_utf8);
        }
        out.push(&rest[..end]);
        rest = &rest[end..];
    }
    out
}

fn parse_batch(reply: &Value) -> Result<BatchResult> {
    let status = match reply["status"].as_str() {
        Some("committed") => BatchStatus::Committed,
        Some("refused") => BatchStatus::Refused,
        Some("rolled_back") => BatchStatus::RolledBack,
        Some("rollback_failed") => BatchStatus::RollbackFailed,
        Some("readback") => BatchStatus::Unknown,
        other => bail!("studio-write-unparseable: status {other:?}"),
    };
    let entries = reply["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            Ok(EntryOutcome {
                instance_path: e["path"]
                    .as_str()
                    .ok_or_else(|| anyhow!("studio-write-unparseable: entry without path"))?
                    .to_string(),
                status: e["status"].as_str().unwrap_or("unknown").to_string(),
                digest: e["digest"].as_str().map(str::to_string),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(BatchResult {
        status,
        reason: reply["reason"].as_str().map(str::to_string),
        entries,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connector_errors_drop_the_plugin_frames_and_name_a_closed_window() {
        let frames = "sabuiltin_Assistant.rbxm.Assistant.Tools.ExecuteLuauTool:285: sabuiltin_Assistant.rbxm.Assistant.Util.CommandExecution:80: ";
        let read = |text: &str| tool_error(&format!("{frames}{text}"));
        assert_eq!(read("AssistantCommand:34: boom"), "AssistantCommand:34: boom");
        assert_eq!(read("AssistantCommand:9: studio-read-root: X is missing"), "studio-read-root: X is missing");
        assert!(tool_error("Place is not open").contains("the window closed"));
    }

    #[test]
    fn reply_decoding_refuses_truncation_and_missing_markers() {
        assert_eq!(
            decode_reply("<<HR\n{\"a\":1}\nHR>>").unwrap(),
            json!({"a": 1})
        );
        let cut = format!("<<HR\n{{\"a\":\"{}{TRUNCATED}", "x".repeat(10));
        assert!(decode_reply(&cut)
            .unwrap_err()
            .to_string()
            .starts_with("studio-return-truncated"));
        assert!(decode_reply("{}")
            .unwrap_err()
            .to_string()
            .starts_with("studio-reply-unparseable"));
    }

    #[test]
    fn request_long_string_level_avoids_collisions() {
        let code = luau_request("return 1", &json!({"t": "]]x]=]"}));
        assert!(code.starts_with("local RequestJson = [==[{"));
    }

    #[test]
    fn split_keeps_utf8_boundaries() {
        let parts = split_at_chars("aé€b", 2);
        assert_eq!(parts.concat(), "aé€b");
        assert!(parts.iter().all(|p| !p.is_empty()));
        assert_eq!(split_at_chars("", 4), vec![""]);
    }

    #[test]
    fn batch_validation_names_the_problem() {
        let update = |path: &str, expected: Option<&str>| BatchEntry {
            instance_path: path.into(),
            expected_digest: expected.map(str::to_string),
            new_text: "x".into(),
            create: None,
        };
        let good = digest(b"old");
        assert!(validate_batch(&[update("A/B", Some(&good))]).is_ok());
        assert!(validate_batch(&[update("A/B", None)]).is_err());
        assert!(validate_batch(&[update("A/B", Some(&good)), update("A/B", Some(&good))]).is_err());
        let mut create = update("A/New%2FOne", None);
        create.create = Some(Create {
            class_name: "ModuleScript".into(),
            parent: "A".into(),
        });
        assert!(validate_batch(std::slice::from_ref(&create)).is_ok());
        assert_eq!(entry_request(&create)["create"]["name"], "New/One");
        create.create = Some(Create {
            class_name: "Part".into(),
            parent: "A".into(),
        });
        assert!(validate_batch(&[create]).is_err());
    }
}
