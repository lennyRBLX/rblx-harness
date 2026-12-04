//! One `luau-lsp lsp --stdio --studio-place-id <PlaceId>` child: JSON-RPC framing, server
//! requests, and the warm-up that readies the workspace before the plugin's tree arrives.
use super::paths;
use anyhow::{anyhow, bail, Context as _, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Duration,
};

/// How a child is started. Tests and the broker build it from the installed binary.
#[derive(Clone, Debug)]
pub struct Launch {
    pub binary: PathBuf,
    /// Harness `tools/` folder holding `globalTypes.d.luau` and `base.luaurc`.
    pub tools: PathBuf,
    /// Workspace root: an empty private folder.
    pub root: PathBuf,
}

/// The `luau-lsp` settings section. The sourcemap is off: the plugin's tree replaces it.
pub fn settings() -> Value {
    json!({
        "platform": {"type": "roblox"},
        "sourcemap": {"enabled": false, "autogenerate": false},
        "plugin": {"enabled": false},
        "diagnostics": {"workspace": false, "strictDatamodelTypes": false},
        "inlayHints": {
            "parameterNames": "all",
            "variableTypes": true,
            "parameterTypes": true,
            "functionReturnTypes": true,
            "hideHintsForErrorTypes": true
        },
        "completion": {"imports": {"enabled": false}, "addParentheses": false},
        "hover": {"enabled": true, "showTableKinds": false},
        "telemetry": {"enabled": false}
    })
}

const DROPPED_TREE: &str = "unknown notification method: $/plugin/full";
const BIND_FAILED: &str = "Studio plugin listener disabled";
const STDERR_LINES: usize = 20;

#[derive(Default)]
struct Shared {
    pending: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    stderr: Mutex<VecDeque<String>>,
    tree_dropped: AtomicBool,
    bind_failed: AtomicBool,
    closed: AtomicBool,
}

pub struct LspChild {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    shared: Arc<Shared>,
    next: AtomicU64,
    pub capabilities: Value,
    timeout: Duration,
}

fn write_frame(stdin: &mut impl Write, message: &Value) -> std::io::Result<()> {
    let body = message.to_string();
    write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    stdin.flush()
}

fn read_frame(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
        }
    }
    let mut body = vec![0; length?];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

fn reply_to_server(message: &Value) -> Value {
    let result = match message["method"].as_str() {
        Some("workspace/configuration") => Value::Array(
            message["params"]["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| {
                    if item["section"]
                        .as_str()
                        .unwrap_or("luau-lsp")
                        .starts_with("luau-lsp")
                    {
                        settings()
                    } else {
                        Value::Null
                    }
                })
                .collect(),
        ),
        _ => Value::Null,
    };
    json!({"jsonrpc": "2.0", "id": message["id"], "result": result})
}

impl LspChild {
    /// Starts the server for `place_id`, initializes it and readies its workspace.
    pub fn start(launch: &Launch, place_id: u64) -> Result<Self> {
        let mut command = Command::new(&launch.binary);
        command
            .args(["lsp", "--stdio", "--studio-place-id"])
            .arg(place_id.to_string())
            .arg("--flag:LuauSolverV2=true")
            .arg("--definitions")
            .arg(format!(
                "@roblox={}",
                launch.tools.join("globalTypes.d.luau").display()
            ))
            .arg("--base-luaurc")
            .arg(launch.tools.join("base.luaurc"))
            .current_dir(&launch.root)
            .env_remove("LUAU_LSP_STUDIO_PLACE_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .with_context(|| format!("lsp-spawn-failed: {}", launch.binary.display()))?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let shared = Arc::new(Shared::default());
        let stdin = Arc::new(Mutex::new(stdin));
        {
            let shared = Arc::clone(&shared);
            let writer = Arc::clone(&stdin);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stdout);
                while let Some(message) = read_frame(&mut reader) {
                    let is_request = message.get("method").is_some() && message.get("id").is_some();
                    if is_request {
                        let _ =
                            write_frame(&mut *writer.lock().unwrap(), &reply_to_server(&message));
                    } else if let Some(method) = message["method"].as_str() {
                        if method == "window/logMessage" || method == "window/showMessage" {
                            let text = message["params"]["message"].as_str().unwrap_or("");
                            if text.contains(DROPPED_TREE) {
                                shared.tree_dropped.store(true, Ordering::SeqCst);
                            }
                        }
                    } else if let Some(id) = message["id"].as_u64() {
                        if let Some(tx) = shared.pending.lock().unwrap().remove(&id) {
                            let _ = tx.send(message);
                        }
                    }
                }
                shared.closed.store(true, Ordering::SeqCst);
                shared.pending.lock().unwrap().clear();
            });
        }
        {
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines() {
                    let Ok(line) = line else { break };
                    if line.contains(BIND_FAILED) {
                        shared.bind_failed.store(true, Ordering::SeqCst);
                    }
                    let mut lines = shared.stderr.lock().unwrap();
                    if lines.len() == STDERR_LINES {
                        lines.pop_front();
                    }
                    lines.push_back(line.chars().take(300).collect());
                }
            });
        }
        let mut server = Self {
            child,
            stdin,
            shared,
            next: AtomicU64::new(0),
            capabilities: Value::Null,
            timeout: Duration::from_secs(90),
        };
        server.initialize(&launch.root)?;
        Ok(server)
    }

    fn initialize(&mut self, root: &Path) -> Result<()> {
        let root_uri = paths::root_uri(root);
        let result = self.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": root_uri,
                "workspaceFolders": [{"uri": root_uri, "name": "studio"}],
                "capabilities": {
                    "general": {"positionEncodings": ["utf-16"]},
                    "workspace": {"configuration": true, "workspaceFolders": true, "symbol": {}},
                    "textDocument": {
                        "synchronization": {"didSave": false},
                        "diagnostic": {"dynamicRegistration": false},
                        "hover": {"contentFormat": ["markdown", "plaintext"]},
                        "completion": {"completionItem": {"documentationFormat": ["markdown", "plaintext"], "snippetSupport": false}},
                        "signatureHelp": {"signatureInformation": {"documentationFormat": ["markdown", "plaintext"], "parameterInformation": {"labelOffsetSupport": true}}},
                        "definition": {}, "typeDefinition": {}, "references": {},
                        "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
                        "foldingRange": {}, "documentLink": {}, "colorProvider": {},
                        "callHierarchy": {}, "inlayHint": {},
                        "rename": {"prepareSupport": true},
                        "codeAction": {
                            "codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports"]}},
                            "resolveSupport": {"properties": ["edit"]},
                            "dataSupport": true
                        },
                        "semanticTokens": {
                            "requests": {"full": true},
                            "tokenTypes": [], "tokenModifiers": [],
                            "formats": ["relative"]
                        }
                    }
                }
            }),
        )?;
        self.capabilities = result["capabilities"].clone();
        self.notify("initialized", json!({}))?;
        self.notify(
            "workspace/didChangeConfiguration",
            json!({"settings": {"luau-lsp": settings()}}),
        )?;
        // The workspace loads lazily on the first document. A plugin tree that arrives before
        // then is dropped, so open and close a warm-up document now.
        let warmup = format!("{root_uri}/harness-warmup.luau");
        self.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": warmup, "languageId": "luau", "version": 1, "text": ""}}),
        )?;
        self.request(
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": warmup}}),
        )?;
        self.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": warmup}}),
        )?;
        Ok(())
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        let mut stdin = self.stdin.lock().unwrap();
        write_frame(
            &mut *stdin,
            &json!({"jsonrpc": "2.0", "method": method, "params": params}),
        )
        .map_err(|_| anyhow!("lsp-crashed: the language server closed its input"))
    }

    pub fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        if self.shared.closed.load(Ordering::SeqCst) {
            bail!("lsp-crashed: the language server exited")
        }
        self.shared.pending.lock().unwrap().insert(id, tx);
        {
            let mut stdin = self.stdin.lock().unwrap();
            if write_frame(
                &mut *stdin,
                &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
            )
            .is_err()
            {
                self.shared.pending.lock().unwrap().remove(&id);
                bail!("lsp-crashed: the language server closed its input")
            }
        }
        let message = match rx.recv_timeout(self.timeout) {
            Ok(message) => message,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.shared.pending.lock().unwrap().remove(&id);
                bail!(
                    "lsp-timeout: {method} took longer than {} s",
                    self.timeout.as_secs()
                )
            }
            Err(_) => bail!("lsp-crashed: the language server exited during {method}"),
        };
        if let Some(error) = message.get("error").filter(|e| !e.is_null()) {
            bail!(
                "lsp-error: {method}: {}",
                error["message"].as_str().unwrap_or("unknown error")
            )
        }
        Ok(message["result"].clone())
    }

    /// Whether the process still runs.
    pub fn alive(&mut self) -> bool {
        !self.shared.closed.load(Ordering::SeqCst) && matches!(self.child.try_wait(), Ok(None))
    }

    /// The plugin's tree reached the server before its workspace was ready and was dropped.
    pub fn tree_dropped(&self) -> bool {
        self.shared.tree_dropped.load(Ordering::SeqCst)
    }

    /// The server could not bind its plugin port.
    pub fn bind_failed(&self) -> bool {
        self.shared.bind_failed.load(Ordering::SeqCst)
    }

    /// Recent stderr lines (status lines only; the server prints no document text there).
    pub fn stderr_tail(&self) -> Vec<String> {
        self.shared.stderr.lock().unwrap().iter().cloned().collect()
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for LspChild {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
