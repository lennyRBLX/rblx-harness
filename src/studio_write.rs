//! Studio target for harness writers: project paths mapped to the Studio layout, pending writes
//! held in memory over a `SourceSet`, LSP-style text edits turned into a batch, and Lute helpers
//! fed over loopback so no script source reaches disk. Every batch is committed with one
//! `StudioRpc::apply_batch` call.
use crate::source::{Scope, SourceCache, SourceSet};
use crate::studio_link::{BatchEntry, BatchResult, BatchStatus, Create, StudioRpc};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Services whose script trees the harness writers touch; each always exists in a place.
pub const WRITE_ROOTS: [&str; 3] = ["ReplicatedStorage", "ServerScriptService", "StarterPlayer"];
pub const SERVICES: &str = "ServerScriptService/Services";
pub const PLACE_SERVICES: &str = "ServerScriptService/PlaceServices";
pub const CONTROLLERS: &str = "StarterPlayer/StarterPlayerScripts/Controllers";
pub const PLACE_CONTROLLERS: &str = "StarterPlayer/StarterPlayerScripts/PlaceControllers";
pub const PLACE_CHILDREN_GUI: &str = "StarterPlayer/StarterPlayerScripts/PlaceChildren/Gui";
pub const TYPES: &str = "ReplicatedStorage/Types";
/// Where player data lives when `manifest.json` names no `player_data` path.
const PLAYER_DATA: &str = "ServerScriptService/Services/PlayerData";

/// The PlayerData module's instance path: `player_data` in the manifest of the project in the
/// working folder, or the standard path. Its `Default`, `Development` and `Typed` children hold
/// the data.
pub fn player_data() -> Result<String> {
    let text = match std::fs::read_to_string("manifest.json") {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(PLAYER_DATA.into()),
        Err(e) => return Err(e).context("cannot read manifest.json"),
    };
    let manifest: Value = serde_json::from_str(&text).context("manifest.json is not valid JSON")?;
    let path = match &manifest["player_data"] {
        Value::Null => return Ok(PLAYER_DATA.into()),
        Value::String(path) => {
            container_path(path).context("manifest.json player_data is not an instance path")?
        }
        _ => bail!("manifest.json player_data must be an instance path in quotes"),
    };
    ensure!(
        parent_of(&path).is_some(),
        "manifest.json player_data must name a module below a service"
    );
    Ok(path)
}

/// The escaped `/` path a container path names: a `/` path, a JSON array of names, or a dot
/// path split at every dot.
pub fn container_path(input: &str) -> Result<String> {
    let names = crate::lsp::paths::container_names(input)?;
    let names: Vec<String> = names.iter().map(|name| escape_segment(name)).collect();
    Ok(names.join("/"))
}

/// Escapes one instance name the way `Codec.instancePath` does.
pub fn escape_segment(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for byte in name.bytes() {
        if !(32..=126).contains(&byte) || matches!(byte, b'%' | b'/' | b'|') {
            out.push_str(&format!("%{byte:02X}"));
        } else {
            out.push(byte as char);
        }
    }
    out
}

/// Joins an escaped parent path and a raw child name.
pub fn child(parent: &str, name: &str) -> String {
    format!("{parent}/{}", escape_segment(name))
}

/// The parent of an escaped instance path.
pub fn parent_of(path: &str) -> Option<&str> {
    path.rsplit_once('/').map(|(parent, _)| parent)
}

#[derive(Clone)]
enum Pending {
    Update(String),
    Create { class_name: String, text: String },
}

/// Writes staged in memory against a `SourceSet`; `batch` turns them into one commit. It has no
/// `Debug`, so staged text cannot reach logs.
pub struct StudioWrites<'a> {
    set: &'a SourceSet,
    pending: BTreeMap<String, Pending>,
}

impl<'a> StudioWrites<'a> {
    pub fn new(set: &'a SourceSet) -> Self {
        Self {
            set,
            pending: BTreeMap::new(),
        }
    }

    pub fn set(&self) -> &SourceSet {
        self.set
    }

    fn count(&self, path: &str) -> usize {
        self.set
            .entries
            .iter()
            .filter(|e| e.instance_path == path)
            .count()
    }

    /// Whether a script is at `path`, counting staged creates. Ambiguous paths are an error.
    pub fn exists(&self, path: &str) -> Result<bool> {
        match self.count(path) {
            0 => Ok(matches!(
                self.pending.get(path),
                Some(Pending::Create { .. })
            )),
            1 => Ok(true),
            _ => bail!("studio-path-ambiguous: several scripts share {path}"),
        }
    }

    /// Whether any script sits below `path`, counting staged creates.
    pub fn has_descendants(&self, path: &str) -> bool {
        let prefix = format!("{path}/");
        self.set
            .entries
            .iter()
            .any(|e| e.instance_path.starts_with(&prefix))
            || self.pending.keys().any(|k| k.starts_with(&prefix))
    }

    /// Current text at `path`: the staged text, else Studio's text, else `None`.
    pub fn read(&self, path: &str) -> Result<Option<String>> {
        if let Some(pending) = self.pending.get(path) {
            return Ok(Some(match pending {
                Pending::Update(text) | Pending::Create { text, .. } => text.clone(),
            }));
        }
        if !self.exists(path)? {
            return Ok(None);
        }
        Ok(self.set.get(path).map(|e| e.text.to_string()))
    }

    /// Stages `text` at `path`: an update when a script is there, else a create of
    /// `class_name` under the parent path.
    pub fn put(&mut self, path: &str, text: String, class_name: &str) -> Result<()> {
        ensure!(
            parent_of(path).is_some(),
            "studio-path-invalid: {path} has no parent"
        );
        let next = if self.count(path) > 0 {
            self.exists(path)?;
            Pending::Update(text)
        } else {
            let class_name = match self.pending.get(path) {
                Some(Pending::Create { class_name, .. }) => class_name.clone(),
                _ => class_name.to_string(),
            };
            Pending::Create { class_name, text }
        };
        self.pending.insert(path.to_string(), next);
        Ok(())
    }

    /// Paths with staged changes, in order.
    pub fn touched(&self) -> Vec<&str> {
        self.pending.keys().map(String::as_str).collect()
    }

    /// The batch for every staged change; updates whose text is unchanged are dropped.
    pub fn batch(&self) -> Result<Vec<BatchEntry>> {
        let mut out = Vec::new();
        for (path, pending) in &self.pending {
            match pending {
                Pending::Update(text) => {
                    let entry = self.set.get(path).ok_or_else(|| {
                        anyhow!("studio-path-ambiguous: several scripts share {path}")
                    })?;
                    if entry.text.as_ref() == text {
                        continue;
                    }
                    out.push(BatchEntry {
                        instance_path: path.clone(),
                        expected_digest: Some(entry.digest.clone()),
                        new_text: text.clone(),
                        create: None,
                    });
                }
                Pending::Create { class_name, text } => out.push(BatchEntry {
                    instance_path: path.clone(),
                    expected_digest: None,
                    new_text: text.clone(),
                    create: Some(Create {
                        class_name: class_name.clone(),
                        parent: parent_of(path).unwrap_or_default().to_string(),
                    }),
                }),
            }
        }
        Ok(out)
    }
}

/// Where Studio writes go: the Studio to target and, for tests, the MCP command.
#[derive(Clone, Debug, Default)]
pub struct StudioTarget {
    pub studio_id: String,
    pub mcp_cmd: Option<String>,
}

impl StudioTarget {
    /// Takes `--studio-id <id>` and `--mcp-cmd <cmd>` (or `--flag=value`) out of `args`.
    /// Returns `None` when no Studio id is given.
    pub fn take_from(args: &mut Vec<OsString>) -> Result<Option<Self>> {
        let mut studio_id = None;
        let mut mcp_cmd = None;
        let mut i = 0;
        while i < args.len() {
            let token = args[i].to_string_lossy().into_owned();
            let (key, inline) = match token.split_once('=') {
                Some((k, v)) => (k.to_string(), Some(v.to_string())),
                None => (token.clone(), None),
            };
            if key != "--studio-id" && key != "--mcp-cmd" {
                i += 1;
                continue;
            }
            args.remove(i);
            let value = match inline {
                Some(v) => v,
                None => {
                    ensure!(i < args.len(), "{key} requires a value");
                    args.remove(i).to_string_lossy().into_owned()
                }
            };
            if key == "--studio-id" {
                studio_id = Some(value);
            } else {
                mcp_cmd = Some(value);
            }
        }
        match studio_id {
            Some(studio_id) if !studio_id.trim().is_empty() => {
                Ok(Some(Self { studio_id, mcp_cmd }))
            }
            Some(_) => bail!("--studio-id requires a value"),
            None => {
                ensure!(mcp_cmd.is_none(), "--mcp-cmd needs --studio-id");
                Ok(None)
            }
        }
    }

    pub fn connect(&self) -> Result<StudioRpc> {
        let mut rpc = StudioRpc::new(self.mcp_cmd.as_deref(), 30)?;
        rpc.set_target(&self.studio_id);
        rpc.set_datamodel("Edit");
        Ok(rpc)
    }
}

/// Reads the writer roots of the target place into memory, with the service that holds `path`
/// when it is another one.
pub fn read_write_roots(rpc: &mut StudioRpc, path: Option<&str>) -> Result<SourceSet> {
    let mut roots = WRITE_ROOTS.map(str::to_string).to_vec();
    let service = path.and_then(|p| p.split('/').next());
    roots.extend(
        service
            .filter(|s| !WRITE_ROOTS.contains(s))
            .map(str::to_string),
    );
    rpc.read_sources(&Scope::Roots(roots), &mut SourceCache::new())
}

/// Submits `batch` in one commit and turns anything but `Committed` into an error that names
/// each entry's state.
pub fn commit(rpc: &mut StudioRpc, batch: &[BatchEntry]) -> Result<BatchResult> {
    if batch.is_empty() {
        return Ok(BatchResult {
            status: BatchStatus::Committed,
            reason: None,
            entries: Vec::new(),
        });
    }
    let result = rpc.apply_batch(batch)?;
    if result.status == BatchStatus::Committed {
        return Ok(result);
    }
    let states: Vec<String> = result
        .entries
        .iter()
        .map(|e| format!("{}={}", e.instance_path, e.status))
        .collect();
    let label = match result.status {
        BatchStatus::Refused => "studio-write-refused",
        BatchStatus::RolledBack => "studio-write-rolled-back",
        BatchStatus::RollbackFailed => "studio-write-rollback-failed",
        BatchStatus::Unknown => "studio-write-unknown",
        BatchStatus::Committed => unreachable!(),
    };
    bail!(
        "{label}: {} [{}]",
        result.reason.as_deref().unwrap_or("no reason"),
        states.join(", ")
    )
}

// ---------------------------------------------------------------- LSP text edits --

/// How `character` counts columns; luau-lsp uses UTF-16 unless negotiated otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PositionEncoding {
    #[default]
    Utf16,
    Utf8,
    Utf32,
}

/// Zero-based LSP position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range,
    pub new_text: String,
}

/// The edits for one script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentEdit {
    pub instance_path: String,
    pub edits: Vec<TextEdit>,
}

fn byte_offset(text: &str, line_starts: &[usize], pos: Position, enc: PositionEncoding) -> usize {
    let Some(&start) = line_starts.get(pos.line as usize) else {
        return text.len();
    };
    let end = line_starts
        .get(pos.line as usize + 1)
        .copied()
        .unwrap_or(text.len());
    let line = &text[start..end];
    let content = line
        .strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .or_else(|| line.strip_suffix('\r'))
        .unwrap_or(line);
    let mut units = 0u32;
    for (offset, ch) in content.char_indices() {
        if units >= pos.character {
            return start + offset;
        }
        units += match enc {
            PositionEncoding::Utf16 => ch.len_utf16() as u32,
            PositionEncoding::Utf8 => ch.len_utf8() as u32,
            PositionEncoding::Utf32 => 1,
        };
    }
    start + content.len()
}

fn line_starts(text: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut starts = vec![0];
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => starts.push(i + 1),
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                starts.push(i + 2);
                i += 1;
            }
            b'\r' => starts.push(i + 1),
            _ => {}
        }
        i += 1;
    }
    starts
}

/// Applies non-overlapping LSP edits to `text`. Edits at one position keep their array order;
/// positions past a line's end clamp to it, as LSP specifies.
pub fn apply_text_edits(text: &str, edits: &[TextEdit], enc: PositionEncoding) -> Result<String> {
    let starts = line_starts(text);
    let mut spans: Vec<(usize, usize, usize)> = edits
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let a = byte_offset(text, &starts, e.range.start, enc);
            let b = byte_offset(text, &starts, e.range.end, enc);
            ensure!(a <= b, "edit-invalid: edit {} ends before it starts", i + 1);
            Ok((a, b, i))
        })
        .collect::<Result<_>>()?;
    spans.sort_by_key(|&(a, b, i)| (a, b, i));
    // luau-lsp can return the same edit twice for one reference; apply it once.
    spans.dedup_by(|next, kept| {
        next.0 == kept.0 && next.1 == kept.1 && edits[next.2].new_text == edits[kept.2].new_text
    });
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (a, b, i) in spans {
        ensure!(
            a >= cursor,
            "edit-overlap: edit {} overlaps an earlier edit",
            i + 1
        );
        out.push_str(&text[cursor..a]);
        out.push_str(&edits[i].new_text);
        cursor = b;
    }
    out.push_str(&text[cursor..]);
    Ok(out)
}

/// Turns document edits into one batch against `set`: every target must be a single existing
/// script, and its expected digest is the one read into `set`.
pub fn apply_workspace_edit(
    set: &SourceSet,
    documents: &[DocumentEdit],
    enc: PositionEncoding,
) -> Result<Vec<BatchEntry>> {
    let mut writes = StudioWrites::new(set);
    for doc in documents {
        let current = writes
            .read(&doc.instance_path)?
            .ok_or_else(|| anyhow!("edit-target-missing: no script at {}", doc.instance_path))?;
        let next = apply_text_edits(&current, &doc.edits, enc)?;
        writes.put(&doc.instance_path, next, "ModuleScript")?;
    }
    writes.batch()
}

fn parse_position(v: &Value) -> Result<Position> {
    Ok(Position {
        line: v["line"]
            .as_u64()
            .ok_or_else(|| anyhow!("edit-invalid: position without line"))? as u32,
        character: v["character"]
            .as_u64()
            .ok_or_else(|| anyhow!("edit-invalid: position without character"))?
            as u32,
    })
}

fn parse_edits(list: &Value) -> Result<Vec<TextEdit>> {
    list.as_array()
        .ok_or_else(|| anyhow!("edit-invalid: edits must be a list"))?
        .iter()
        .map(|e| {
            Ok(TextEdit {
                range: Range {
                    start: parse_position(&e["range"]["start"])?,
                    end: parse_position(&e["range"]["end"])?,
                },
                new_text: e["newText"]
                    .as_str()
                    .ok_or_else(|| anyhow!("edit-invalid: edit without newText"))?
                    .to_string(),
            })
        })
        .collect()
}

/// Reads an LSP `WorkspaceEdit` (`changes` or `documentChanges` of text document edits).
/// `uri_path` maps each document URI to its instance path. File create, rename and delete
/// operations are refused: scripts are created only through writers.
pub fn workspace_edit_documents(
    edit: &Value,
    uri_path: impl Fn(&str) -> Option<String>,
) -> Result<Vec<DocumentEdit>> {
    let mut by_path: BTreeMap<String, Vec<TextEdit>> = BTreeMap::new();
    let mut add = |uri: &str, edits: Vec<TextEdit>| -> Result<()> {
        let path = uri_path(uri).ok_or_else(|| anyhow!("edit-target-unknown: {uri}"))?;
        by_path.entry(path).or_default().extend(edits);
        Ok(())
    };
    if let Some(changes) = edit.get("documentChanges").and_then(Value::as_array) {
        for change in changes {
            if change.get("kind").is_some() {
                bail!(
                    "edit-unsupported: {} operations are not applied to Studio scripts",
                    change["kind"].as_str().unwrap_or("resource")
                );
            }
            let uri = change["textDocument"]["uri"]
                .as_str()
                .ok_or_else(|| anyhow!("edit-invalid: document change without uri"))?;
            add(uri, parse_edits(&change["edits"])?)?;
        }
    } else if let Some(changes) = edit.get("changes").and_then(Value::as_object) {
        for (uri, list) in changes {
            add(uri, parse_edits(list)?)?;
        }
    }
    Ok(by_path
        .into_iter()
        .map(|(instance_path, edits)| DocumentEdit {
            instance_path,
            edits,
        })
        .collect())
}

// ------------------------------------------------------------- Lute over loopback --

/// Result of a Lute run fed over loopback: its exit, its output streams and the JSON it
/// posted to `/output`, if any.
#[derive(Debug)]
pub struct LuteRun {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub posted: Option<Value>,
}

fn http_reply(stream: &mut TcpStream, status: &str, body: &[u8]) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn serve_one(
    stream: TcpStream,
    token: &str,
    input: &[u8],
    posted: &mut Option<Value>,
) -> Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut stream = stream;
    let input_path = format!("/{token}/input");
    let output_path = format!("/{token}/output");
    if method == "GET" && target == input_path {
        http_reply(&mut stream, "200 OK", input);
    } else if method == "POST" && target == output_path && posted.is_none() {
        ensure!(length <= 64 * 1024 * 1024, "loopback body too large");
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body)?;
        match serde_json::from_slice::<Value>(&body) {
            Ok(value) => {
                *posted = Some(value);
                http_reply(&mut stream, "200 OK", b"{}");
            }
            Err(_) => http_reply(&mut stream, "400 Bad Request", b"{}"),
        }
    } else {
        http_reply(&mut stream, "404 Not Found", b"{}");
    }
    Ok(())
}

/// Runs `lute run <script> --loopback <url>` while serving `input` at `<url>/input` and taking
/// one JSON body at `<url>/output`. The listener binds 127.0.0.1 with a random path token.
pub fn run_lute_loopback(
    lute: &Path,
    script: &Path,
    input: &Value,
    timeout: Duration,
) -> Result<LuteRun> {
    let listener = TcpListener::bind("127.0.0.1:0").context("loopback bind failed")?;
    listener.set_nonblocking(true)?;
    let token = uuid::Uuid::new_v4().simple().to_string();
    let url = format!("http://127.0.0.1:{}/{token}", listener.local_addr()?.port());
    let body = serde_json::to_vec(input)?;
    let mut child = Command::new(lute)
        .arg("run")
        .arg(script)
        .arg("--loopback")
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot start {}", lute.display()))?;
    let mut out_pipe = child.stdout.take().unwrap();
    let mut err_pipe = child.stderr.take().unwrap();
    let out_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out_pipe.read_to_string(&mut s);
        s
    });
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err_pipe.read_to_string(&mut s);
        s
    });
    let deadline = Instant::now() + timeout;
    let mut posted = None;
    let status = loop {
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = serve_one(stream, &token, &body, &mut posted);
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.into()),
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("lute timed out after {}s", timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    Ok(LuteRun {
        success: status.success(),
        stdout: out_thread.join().unwrap_or_default(),
        stderr: err_thread.join().unwrap_or_default(),
        posted,
    })
}

// ------------------------------------------------------------------- PlayerData --

/// A data edit refused by a checker; `detail` is the checker's output.
#[derive(Debug)]
pub struct DataRefusal {
    /// `core` (data_write_core) or `shape` (data_shape_diff).
    pub stage: &'static str,
    pub detail: String,
}

/// The texts a data edit staged.
#[derive(Debug)]
pub struct DataApplied {
    /// Instance path of the `Default` module.
    pub path: String,
    pub prior_default: Option<String>,
    pub default: String,
    pub dev: String,
}

/// Applies one paired PlayerData edit to `writes` through `data_write_core` and, when a
/// default exists, `data_shape_diff`, both fed over loopback. Stages `Default`, `Development`
/// and `Typed` under the `player_data` path; the module there must exist in Studio.
pub fn stage_data_edit(
    writes: &mut StudioWrites<'_>,
    key: &str,
    default_lit: &str,
    dev_lit: &str,
) -> Result<std::result::Result<DataApplied, DataRefusal>> {
    let lute = crate::gates::bundled_tool("lute");
    ensure!(lute.exists(), "bundled lute absent");
    let tools = crate::gates::harness_root().join("tools");
    let module = player_data()?;
    if !writes.exists(&module)? && !writes.has_descendants(&module) {
        return Ok(Err(DataRefusal {
            stage: "core",
            detail: format!(
                "0|0|GATE4|no PlayerData module at {module}|set player_data in manifest.json to its instance path"
            ),
        }));
    }
    let default_path = child(&module, "Default");
    let dev_path = child(&module, "Development");
    let typed_path = child(&module, "Typed");
    let prior_default = writes.read(&default_path)?;
    let prior_dev = writes.read(&dev_path)?;
    let run = run_lute_loopback(
        &lute,
        &tools.join("data_write/data_write_core.luau"),
        &json!({
            "keypath": key,
            "default": default_lit,
            "dev": dev_lit,
            "current_default": prior_default,
            "current_dev": prior_dev,
        }),
        Duration::from_secs(60),
    )?;
    let posted = match run.posted {
        Some(posted) if run.success && run.stdout.starts_with("OK") => posted,
        _ => {
            return Ok(Err(DataRefusal {
                stage: "core",
                detail: format!("{}{}", run.stdout, run.stderr),
            }))
        }
    };
    let field = |name: &str| -> Result<String> {
        posted[name]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| anyhow!("data_write_core posted no {name} text"))
    };
    let (default, dev, typed) = (field("default")?, field("dev")?, field("typed")?);
    if let Some(baseline) = &prior_default {
        let beside = parent_of(&module).unwrap_or(SERVICES);
        let folders = [format!("{SERVICES}/"), format!("{beside}/")];
        let migrations: Vec<Value> = writes
            .set()
            .entries
            .iter()
            .filter(|e| folders.iter().any(|f| e.instance_path.starts_with(f)))
            .map(|e| {
                let text = writes
                    .read(&e.instance_path)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| e.text.to_string());
                json!({"path": e.instance_path, "source": text})
            })
            .collect();
        let run = run_lute_loopback(
            &lute,
            &tools.join("data_shape_diff/data_shape_diff.luau"),
            &json!({
                "baseline": baseline,
                "proposed": default,
                "proposed_path": default_path,
                "migrations": migrations,
            }),
            Duration::from_secs(60),
        )?;
        if !run.success || !run.stdout.starts_with("ALLOW") {
            return Ok(Err(DataRefusal {
                stage: "shape",
                detail: format!("{}{}", run.stdout, run.stderr),
            }));
        }
    }
    writes.put(&default_path, default.clone(), "ModuleScript")?;
    writes.put(&dev_path, dev.clone(), "ModuleScript")?;
    writes.put(&typed_path, typed, "ModuleScript")?;
    Ok(Ok(DataApplied {
        path: default_path,
        prior_default,
        default,
        dev,
    }))
}

/// `harness data-write <Key.Path> --default <lit> --dev <lit> --studio-id <id>`: the Studio
/// target of `checks::run_data`. Reads the place, stages the pair and commits one batch.
pub fn run_data(target: &StudioTarget, args: &[OsString]) -> Result<i32> {
    let mut key = None;
    let mut default = None;
    let mut dev = None;
    let mut i = 0;
    while i < args.len() {
        let token = args[i].to_string_lossy().into_owned();
        if matches!(token.as_str(), "--root" | "--default" | "--dev") && i + 1 < args.len() {
            let value = args[i + 1].to_string_lossy().into_owned();
            match token.as_str() {
                "--default" => default = Some(value),
                "--dev" => dev = Some(value),
                _ => {}
            }
            i += 2;
        } else {
            if key.is_none() {
                key = Some(token);
            }
            i += 1;
        }
    }
    let (Some(key), Some(default), Some(dev)) = (key, default, dev) else {
        println!("data_write <Key.Path> --default <lit> --dev <lit> --studio-id <id>");
        return Ok(2);
    };
    if !crate::gates::bundled_tool("lute").exists() {
        println!(
            "data_write: REFUSED\n\n0|0|GATE4|bundled lute absent|install the harness toolchain"
        );
        return Ok(3);
    }
    let module = match player_data() {
        Ok(module) => module,
        Err(e) => {
            println!("data_write: REFUSED\n\n0|0|GATE4|{e:#}|correct manifest.json");
            return Ok(2);
        }
    };
    let default_path = child(&module, "Default");
    let dev_path = child(&module, "Development");
    let mut rpc = match target.connect() {
        Ok(rpc) => rpc,
        Err(e) => {
            println!("data_write: UNAVAILABLE\n\n0|0|GATE4|studio|{e}");
            return Ok(3);
        }
    };
    let set = match read_write_roots(&mut rpc, Some(&module)) {
        Ok(set) => set,
        Err(e) => {
            println!("data_write: UNAVAILABLE\n\n0|0|GATE4|studio|{e}");
            return Ok(3);
        }
    };
    let mut writes = StudioWrites::new(&set);
    match stage_data_edit(&mut writes, &key, &default, &dev)? {
        Ok(_) => {}
        Err(refusal) => {
            println!("data_write: REFUSED\n\n{default_path}:\n");
            let lines: Vec<&str> = refusal
                .detail
                .trim()
                .lines()
                .filter(|l| !l.is_empty() && *l != "OK")
                .collect();
            if refusal.stage == "core" {
                for line in lines {
                    println!("{line}");
                }
            } else {
                let lines: Vec<&str> = lines.into_iter().skip(1).collect();
                let lines = if lines.is_empty() {
                    vec!["shape diff required checker failed [GATE4]"]
                } else {
                    lines
                };
                let re = regex::Regex::new(r"\[(GATE[1-7]|DATA\d+|TYPE\d+)\]")?;
                for line in lines {
                    let rule = re
                        .captures(line)
                        .and_then(|c| c.get(1))
                        .map(|m| m.as_str())
                        .unwrap_or("GATE4");
                    println!("0|0|{rule}|{}|see data_shape_diff", line.replace('|', "/"));
                }
            }
            return Ok(2);
        }
    }
    let batch = writes.batch()?;
    if let Err(e) = commit(&mut rpc, &batch) {
        println!("data_write: FAILED\n\n0|0|GATE3|{key}|{e}");
        return Ok(2);
    }
    println!(
        "data_write: WRITTEN\n\n{default_path}:\n\n{key}|{default}\n\n{dev_path}:\n\n{key}|{dev}"
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceEntry;
    use crate::source_digest::digest;
    use std::sync::Arc;

    fn set(entries: &[(&str, &str)]) -> SourceSet {
        SourceSet {
            place_id: 1,
            entries: entries
                .iter()
                .map(|(p, t)| SourceEntry {
                    instance_path: p.to_string(),
                    class_name: "ModuleScript".into(),
                    run_context: None,
                    digest: digest(t.as_bytes()),
                    text: Arc::from(*t),
                })
                .collect(),
        }
    }

    #[test]
    fn text_edits_follow_lsp_positions() {
        let text = "local a = 1\r\nlocal é€ = a\nreturn a\n";
        let edit = |l1, c1, l2, c2, s: &str| TextEdit {
            range: Range {
                start: Position {
                    line: l1,
                    character: c1,
                },
                end: Position {
                    line: l2,
                    character: c2,
                },
            },
            new_text: s.into(),
        };
        // Rename `a` everywhere; column 10 on line 1 sits after two BMP characters.
        let edits = [
            edit(2, 7, 2, 8, "b"),
            edit(0, 6, 0, 7, "b"),
            edit(1, 11, 1, 12, "b"),
        ];
        let out = apply_text_edits(text, &edits, PositionEncoding::Utf16).unwrap();
        assert_eq!(out, "local b = 1\r\nlocal é€ = b\nreturn b\n");
        let inserts = [
            edit(0, 0, 0, 0, "--a\n"),
            edit(0, 0, 0, 0, "--b\n"),
            edit(9, 0, 9, 0, "!"),
        ];
        let out = apply_text_edits("x", &inserts, PositionEncoding::Utf16).unwrap();
        assert_eq!(out, "--a\n--b\nx!");
        let twice = [edit(0, 0, 0, 1, "y"), edit(0, 0, 0, 1, "y")];
        assert_eq!(apply_text_edits("x", &twice, PositionEncoding::Utf16).unwrap(), "y");
        assert!(apply_text_edits(
            text,
            &[edit(0, 0, 0, 5, ""), edit(0, 3, 0, 6, "")],
            PositionEncoding::Utf16
        )
        .is_err());
        let emoji = "a😀b";
        assert_eq!(
            apply_text_edits(emoji, &[edit(0, 3, 0, 4, "c")], PositionEncoding::Utf16).unwrap(),
            "a😀c"
        );
        assert_eq!(
            apply_text_edits(emoji, &[edit(0, 2, 0, 3, "c")], PositionEncoding::Utf32).unwrap(),
            "a😀c"
        );
    }

    #[test]
    fn workspace_edit_builds_a_digest_checked_batch() {
        let set = set(&[("A/M", "local x = 1\nreturn x\n"), ("A/N", "return 2\n")]);
        let lsp = json!({"changes": {
            "file:///w/studio/A/M.luau": [
                {"range": {"start": {"line": 0, "character": 6}, "end": {"line": 0, "character": 7}}, "newText": "y"},
                {"range": {"start": {"line": 1, "character": 7}, "end": {"line": 1, "character": 8}}, "newText": "y"}
            ]
        }});
        let docs = workspace_edit_documents(&lsp, |uri| {
            uri.strip_prefix("file:///w/studio/")
                .and_then(|p| p.strip_suffix(".luau"))
                .map(str::to_string)
        })
        .unwrap();
        let batch = apply_workspace_edit(&set, &docs, PositionEncoding::Utf16).unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].instance_path, "A/M");
        assert_eq!(batch[0].new_text, "local y = 1\nreturn y\n");
        assert_eq!(
            batch[0].expected_digest.as_deref(),
            Some(set.entries[0].digest.as_str())
        );
        let missing = [DocumentEdit {
            instance_path: "A/Z".into(),
            edits: vec![],
        }];
        assert!(apply_workspace_edit(&set, &missing, PositionEncoding::Utf16).is_err());
        let create = json!({"documentChanges": [{"kind": "create", "uri": "file:///x"}]});
        assert!(workspace_edit_documents(&create, |_| None).is_err());
    }

    #[test]
    fn writes_stage_updates_and_creates_and_drop_noops() {
        let set = set(&[("A/M", "return 1\n"), ("A/Dup", "1"), ("A/Dup", "2")]);
        let mut w = StudioWrites::new(&set);
        w.put("A/M", "return 1\n".into(), "ModuleScript").unwrap();
        w.put("A/New", "return {}\n".into(), "ModuleScript")
            .unwrap();
        assert!(w.exists("A/New").unwrap());
        assert!(w.exists("A/Dup").is_err());
        let batch = w.batch().unwrap();
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].create.as_ref().unwrap().parent, "A");
    }

    #[test]
    fn target_flags_are_taken_from_args() {
        let mut args: Vec<OsString> =
            ["Score", "--studio-id=s1", "--mcp-cmd", "fake", "--dev", "1"]
                .iter()
                .map(OsString::from)
                .collect();
        let t = StudioTarget::take_from(&mut args).unwrap().unwrap();
        assert_eq!(
            (t.studio_id.as_str(), t.mcp_cmd.as_deref()),
            ("s1", Some("fake"))
        );
        assert_eq!(args, ["Score", "--dev", "1"].map(OsString::from));
    }
}
