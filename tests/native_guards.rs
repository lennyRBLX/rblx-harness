//! Studio-layout guards (proposal S14): the sentinel test that keeps script text read from
//! Studio off the filesystem (guard 2), the project file guard and pre-commit hook (guard 3),
//! and the place guard that refuses writes to local or unsaved places (guard 4).
#[path = "support/mcp.rs"]
mod mcp;

use flate2::{write::GzEncoder, Compression};
use rblx_harness::lsp::{port, probe_info, send, BrokerFiles};
use rblx_harness::source_digest::digest;
use rblx_harness::studio_link::{BatchEntry, BatchStatus, StudioRpc};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");
const SUPPORTED: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));
/// Ports 27570 and 27571, apart from the other broker tests.
const LOBBY: u64 = 12768 * 11 + 7570;
const MATCH: u64 = 12768 * 11 + 7571;
const SENTINEL_PATH: &str = "ReplicatedStorage/Modules/Sentinel";

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn executable(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

// ---------------------------------------------------------------------------------------------
// Guard 2: sentinel

/// One harness invocation against the fixture.
enum Invocation {
    /// CLI arguments after `--root <project>`, with optional stdin.
    Cli(Vec<String>, Option<String>),
    /// An MCP tool call.
    Mcp(&'static str, Value),
}

fn cli(args: &[&str]) -> Invocation {
    Invocation::Cli(args.iter().map(|s| s.to_string()).collect(), None)
}

/// Accepted outcomes: CLI exit codes, or for MCP whether `isError` may be true.
enum Accept {
    Codes(&'static [i32]),
    Mcp { error_ok: bool },
}

/// Every command and MCP tool that reads Studio scripts, in run order: reads first, writes
/// last. Add a row for each new command or tool that reads scripts from Studio.
type Case = (&'static str, fn(&Sentinel) -> Invocation, Accept);

const COMMANDS: &[Case] = &[
    (
        "studio organize",
        |_| cli(&["studio", "organize", "--place", "Lobby"]),
        Accept::Codes(&[0]),
    ),
    (
        "check project",
        |_| cli(&["check", "project"]),
        Accept::Codes(&[0, 2]),
    ),
    (
        "check studio --path",
        |_| {
            cli(&[
                "check",
                "studio",
                "--studio-id",
                "fake",
                "--path",
                SENTINEL_PATH,
            ])
        },
        Accept::Codes(&[0, 2]),
    ),
    (
        "check studio --changed (multi_edit hook)",
        |_| {
            let event = json!({"hook_event_name": "PostToolUse", "session_id": "sentinel",
                "tool_name": "mcp__Roblox_Studio__multi_edit",
                "tool_input": {"file_path": "game.ReplicatedStorage.Modules.Sentinel",
                               "studio_id": "fake", "datamodel_type": "Edit", "edits": []}});
            Invocation::Cli(
                vec!["check".into(), "studio".into(), "--changed".into()],
                Some(event.to_string()),
            )
        },
        Accept::Codes(&[0]),
    ),
    (
        "check studio --changed (multi_edit replace_all remnants)",
        |_| {
            let event = json!({"hook_event_name": "PostToolUse", "session_id": "sentinel",
                "tool_name": "mcp__Roblox_Studio__multi_edit",
                "tool_input": {"file_path": "game.ReplicatedStorage.Modules.Sentinel",
                               "studio_id": "fake", "datamodel_type": "Edit",
                               "edits": [{"old_string": "Sentinel.value", "new_string": "x",
                                          "replace_all": true}]}});
            Invocation::Cli(
                vec!["check".into(), "studio".into(), "--changed".into()],
                Some(event.to_string()),
            )
        },
        Accept::Codes(&[0]),
    ),
    (
        "hook spill-guard (unranged script_read)",
        |_| {
            let event = json!({"hook_event_name": "PreToolUse",
                "tool_name": "mcp__Roblox_Studio__script_read",
                "tool_input": {"target_file": "game.ReplicatedStorage.Modules.Sentinel",
                               "studio_id": "fake", "datamodel_type": "Edit"}});
            Invocation::Cli(
                vec!["hook".into(), "spill-guard".into()],
                Some(event.to_string()),
            )
        },
        Accept::Codes(&[0]),
    ),
    (
        "studio census",
        |_| cli(&["studio", "census", "--studio-id", "fake"]),
        Accept::Codes(&[0]),
    ),
    (
        "studio boot (diagnostics)",
        |_| {
            cli(&[
                "studio",
                "boot",
                "--place",
                "Lobby",
                "--console-log",
                "console.log",
            ])
        },
        Accept::Codes(&[0, 2]),
    ),
    (
        "packages record",
        |_| cli(&["packages", "record", "--place", "Lobby"]),
        Accept::Codes(&[0, 2]),
    ),
    (
        "packages status",
        |_| cli(&["packages", "status"]),
        Accept::Codes(&[0, 2]),
    ),
    (
        "inspect diff --studio",
        |_| {
            cli(&[
                "inspect", "diff", "--studio", "--key", "lease-1", "--place", "Lobby",
            ])
        },
        Accept::Codes(&[0]),
    ),
    (
        "inspect diff --studio --drafts",
        |_| cli(&["inspect", "diff", "--studio", "--drafts", "--place", "Lobby"]),
        Accept::Codes(&[0]),
    ),
    (
        "lsp query diagnostics",
        |_| {
            cli(&[
                "lsp",
                "query",
                "diagnostics",
                "--args",
                r#"{"place":"Lobby"}"#,
            ])
        },
        Accept::Codes(&[0]),
    ),
    (
        "test_decode freshness",
        |_| {
            Invocation::Mcp(
                "test_decode",
                json!({"path": "jest.log", "side": "SERVER", "script": "JestDriver",
                       "run": "jest-1", "studio_id": "fake"}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "lsp_diagnostics",
        |_| Invocation::Mcp("lsp_diagnostics", json!({"place": "Lobby"})),
        Accept::Mcp { error_ok: false },
    ),
    (
        "lsp_symbols workspace",
        |_| {
            Invocation::Mcp(
                "lsp_symbols",
                json!({"place": "Lobby", "kind": "workspace", "query": ""}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "lsp_symbols document",
        |_| {
            Invocation::Mcp(
                "lsp_symbols",
                json!({"place": "Lobby", "kind": "document", "path": SENTINEL_PATH}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "lsp_navigate references",
        |_| {
            Invocation::Mcp(
                "lsp_navigate",
                json!({"place": "Lobby", "kind": "references", "path": SENTINEL_PATH,
                       "line": 5, "column": 19}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "lsp_inspect hover",
        |_| {
            Invocation::Mcp(
                "lsp_inspect",
                json!({"place": "Lobby", "kind": "hover", "path": SENTINEL_PATH,
                       "line": 5, "column": 19}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "lsp_inspect semantic_tokens",
        |_| {
            Invocation::Mcp(
                "lsp_inspect",
                json!({"place": "Lobby", "kind": "semantic_tokens", "path": SENTINEL_PATH}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "lsp_edit rename preview",
        |_| {
            Invocation::Mcp(
                "lsp_edit",
                json!({"place": "Lobby", "kind": "rename", "path": SENTINEL_PATH,
                       "line": 5, "column": 25, "new_name": "count"}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "lsp_edit rename apply",
        |_| {
            Invocation::Mcp(
                "lsp_edit",
                json!({"place": "Lobby", "kind": "rename", "path": SENTINEL_PATH,
                       "line": 5, "column": 25, "new_name": "count", "apply": true}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "search_scripts (context)",
        |f| {
            Invocation::Mcp(
                "search_scripts",
                json!({"place": "Lobby", "queries": [f.marker], "context": 2, "vendored": true}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "lsp query search",
        |f| {
            let args = json!({"place": "Lobby", "queries": [f.marker]}).to_string();
            cli(&["lsp", "query", "search", "--args", &args])
        },
        Accept::Codes(&[0]),
    ),
    (
        "read_script",
        |_| Invocation::Mcp("read_script", json!({"place": "Lobby", "path": SENTINEL_PATH})),
        Accept::Mcp { error_ok: false },
    ),
    (
        "read_script by studio_id (dotted name, find)",
        |f| {
            Invocation::Mcp(
                "read_script",
                json!({"studio_id": "fake", "find": f.marker,
                       "path": "ReplicatedStorage/Modules/Sentinel.spec"}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "edit_script (dotted name)",
        |f| {
            Invocation::Mcp(
                "edit_script",
                json!({"place": "Lobby", "path": "ReplicatedStorage/Modules/Sentinel.spec",
                       "pairs": [{"find": format!("{} spec", f.marker),
                                  "replace": format!("{} edited spec", f.marker)}]}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "project_inspect",
        |_| Invocation::Mcp("project_inspect", json!({"place": "Lobby", "symbols": true})),
        Accept::Mcp { error_ok: false },
    ),
    (
        "debug_console",
        |_| {
            Invocation::Mcp(
                "debug_console",
                json!({"path": "console.log", "place": "Lobby"}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "types write --studio-id",
        |_| {
            let request = json!({"operations": [{"scope": "public", "action": "create",
                "owner": "Marker", "type_name": "Mark",
                "declaration": "export type Mark = { n: number }"}]});
            cli(&[
                "types",
                "write",
                "--request",
                &request.to_string(),
                "--studio-id",
                "fake",
            ])
        },
        Accept::Codes(&[0]),
    ),
    (
        "data-write --studio-id",
        |_| {
            cli(&[
                "data-write",
                "Coins.Amount",
                "--default",
                "0",
                "--dev",
                "100",
                "--studio-id",
                "fake",
            ])
        },
        Accept::Codes(&[0]),
    ),
    (
        "write_boilerplate studio_id",
        |_| {
            Invocation::Mcp(
                "write_boilerplate",
                json!({"kind": "module", "name": "MarkerUnits", "studio_id": "fake"}),
            )
        },
        Accept::Mcp { error_ok: false },
    ),
    (
        "studio source persist --pairs",
        |f| {
            let current = digest(f.source(SENTINEL_PATH).as_bytes());
            let pairs =
                json!([{"find": "Returns the marker.", "replace": "Returns the marker text."}]);
            Invocation::Cli(
                [
                    "studio",
                    "source",
                    "persist",
                    "--studio-id",
                    "fake",
                    "--path",
                    r#"["ReplicatedStorage","Modules","Sentinel"]"#,
                    "--expected-digest",
                    &current,
                    "--pairs",
                    "-",
                ]
                .iter()
                .map(|s| s.to_string())
                .collect(),
                Some(pairs.to_string()),
            )
        },
        Accept::Codes(&[0]),
    ),
    (
        "studio attributes audit",
        |_| {
            cli(&[
                "studio",
                "attributes",
                "audit",
                "--path",
                "ReplicatedStorage",
                "--studio-id",
                "fake",
            ])
        },
        Accept::Codes(&[0]),
    ),
    (
        "studio backup",
        |_| {
            cli(&[
                "studio",
                "backup",
                "ReplicatedStorage/Modules",
                "--label",
                "sentinel",
                "--studio-id",
                "fake",
            ])
        },
        Accept::Codes(&[0]),
    ),
    (
        "studio checkpoint compare",
        |_| {
            cli(&[
                "studio",
                "checkpoint",
                "compare",
                "--label",
                "sentinel",
                "--studio-id",
                "fake",
            ])
        },
        Accept::Codes(&[0]),
    ),
    (
        "studio checkpoint restore",
        |_| {
            cli(&[
                "studio",
                "checkpoint",
                "restore",
                "--label",
                "sentinel",
                "--studio-id",
                "fake",
            ])
        },
        Accept::Codes(&[0]),
    ),
    (
        "studio models pull (holds scripts)",
        |_| {
            cli(&[
                "studio",
                "models",
                "pull",
                "ReplicatedStorage/Modules",
                "--out",
                ".harness/models/Modules.rbxm",
                "--studio-id",
                "fake",
            ])
        },
        Accept::Codes(&[2]),
    ),
];

struct Sentinel {
    _tmp: tempfile::TempDir,
    marker: String,
    home: PathBuf,
    project: PathBuf,
    tmp: PathBuf,
    state: PathBuf,
    wrapper: PathBuf,
}

impl Sentinel {
    fn new() -> Self {
        // Not canonicalized: the broker socket path must stay within the Unix limit.
        let tmp_dir = tempfile::tempdir().unwrap();
        let base = tmp_dir.path().to_path_buf();
        let (home, project, tmp, studio) = (
            base.join("home"),
            base.join("project"),
            base.join("tmp"),
            base.join("studio"),
        );
        for dir in [&home, &project, &tmp, &studio] {
            fs::create_dir_all(dir).unwrap();
        }
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        let lsp = bin.join("luau-lsp");
        fs::copy(Path::new(SOURCE).join("tools/luau-lsp/luau-lsp"), &lsp).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&lsp, fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Style and correctness rules read the API globals cache; a stub keeps them offline.
        let cache = home.join(".cache/harness");
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            cache.join("api_globals.luau"),
            r#"return { services = { "Players", "ReplicatedStorage", "ServerScriptService", "Workspace" } }"#,
        )
        .unwrap();
        let mut manifest: Value = serde_json::from_str(
            &fs::read_to_string(
                Path::new(SOURCE).join("tests/fixtures/studio_organize/manifest.json"),
            )
            .unwrap(),
        )
        .unwrap();
        manifest["layout"] = json!("studio");
        fs::write(project.join("manifest.json"), manifest.to_string()).unwrap();
        fs::write(
            project.join("AGENTS.md"),
            format!("# Game\n\n## places\n\nLobby|{LOBBY}\nMatch|{MATCH}\n"),
        )
        .unwrap();
        fs::write(project.join(".roblox"), "").unwrap();
        let state = studio.join("studio.json");
        let wrapper = studio.join("studio.sh");
        executable(
            &wrapper,
            &format!(
                "#!/bin/sh\nexec /usr/bin/python3 '{}' '{}'\n",
                Path::new(SOURCE)
                    .join("tests/fixtures/guards/fake_studio.py")
                    .display(),
                state.display()
            ),
        );
        let marker = format!("zqSentinel{}", uuid::Uuid::new_v4().simple());
        fs::write(
            &state,
            json!({"place_id": LOBBY, "scripts": [], "instances": [], "strict_parents": true})
                .to_string(),
        )
        .unwrap();
        Self {
            _tmp: tmp_dir,
            marker,
            home,
            project,
            tmp,
            state,
            wrapper,
        }
    }

    fn state(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    fn edit_state(&self, edit: impl FnOnce(&mut Value)) {
        let mut state = self.state();
        edit(&mut state);
        fs::write(&self.state, state.to_string()).unwrap();
    }

    fn source(&self, path: &str) -> String {
        self.state()["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["path"] == path)
            .unwrap()["source"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// The scripts that carry the sentinel, in comments and string literals only.
    fn scripts(&self) -> Vec<(&'static str, &'static str, String)> {
        let s = &self.marker;
        vec![
            (
                SENTINEL_PATH,
                "ModuleScript",
                format!("--!strict\n-- {s} module comment\nlocal Sentinel = {{}}\n--- Returns the marker.\nfunction Sentinel.value(n: number): string\n\treturn \"{s}\" .. tostring(n)\nend\nreturn Sentinel\n"),
            ),
            (
                "ReplicatedStorage/Modules/Sentinel.spec",
                "ModuleScript",
                format!("-- {s} spec\nreturn function() end\n"),
            ),
            (
                "ServerScriptService/Modules/SentinelUser",
                "ModuleScript",
                format!("--!strict\n-- {s} user\nlocal ReplicatedStorage = game:GetService(\"ReplicatedStorage\")\nlocal Sentinel = require(ReplicatedStorage.Modules.Sentinel)\nlocal label: string = Sentinel.value(1)\nreturn {{ label = label, note = \"{s}\" }}\n"),
            ),
            (
                "ServerScriptService/Services/PlayerData",
                "ModuleScript",
                format!("-- {s} data\nreturn {{}}\n"),
            ),
            // Holds the editor draft, so no write in the list is refused for it.
            (
                "ServerScriptService/Modules/SentinelDraft",
                "ModuleScript",
                format!("-- {s} stored\nreturn {{}}\n"),
            ),
        ]
    }

    fn command(&self) -> Command {
        let mut command = Command::new(BIN);
        command
            .env("HOME", &self.home)
            .env("USERPROFILE", &self.home)
            .env("TMPDIR", &self.tmp)
            .env("ROBLOX_STUDIO_MCP", &self.wrapper)
            .env_remove("XDG_CACHE_HOME")
            .env_remove("RBLX_HARNESS_TESTING")
            .arg("--root")
            .arg(&self.project);
        command
    }

    fn socket(&self) -> PathBuf {
        BrokerFiles::new(&self.home, &self.project).unwrap().socket
    }

    fn start_broker(&self) -> Broker {
        let child = self
            .command()
            .args(["lsp", "serve", "--idle-seconds", "300"])
            .stdout(Stdio::null())
            .stderr(fs::File::create(self.state.with_file_name("broker.log")).unwrap())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while send(
            &self.socket(),
            &json!({"op": "ping"}),
            Duration::from_secs(5),
        )
        .is_err()
        {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "broker did not answer: {}",
                fs::read_to_string(self.state.with_file_name("broker.log")).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        Broker {
            socket: self.socket(),
            child: Some(child),
        }
    }

    fn run(&self, invocation: Invocation) -> (Option<i32>, Value, String) {
        match invocation {
            Invocation::Cli(args, stdin) => {
                let mut child = self
                    .command()
                    .args(&args)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap();
                let mut input = child.stdin.take().unwrap();
                if let Some(stdin) = stdin {
                    input.write_all(stdin.as_bytes()).unwrap();
                }
                drop(input);
                let out = child.wait_with_output().unwrap();
                (out.status.code(), Value::Null, text(&out))
            }
            Invocation::Mcp(tool, args) => {
                let (tmp, wrapper) = (self.tmp.to_string_lossy(), self.wrapper.to_string_lossy());
                let envs = [
                    ("TMPDIR", tmp.as_ref()),
                    ("ROBLOX_STUDIO_MCP", wrapper.as_ref()),
                    ("RBLX_HARNESS_TESTING", "1"),
                ];
                let result = mcp::call_env(&self.project, &self.home, &envs, tool, args);
                let shown = result.to_string();
                (None, result, shown)
            }
        }
    }
}

/// A broker process that is stopped when the test ends, pass or fail.
struct Broker {
    socket: PathBuf,
    child: Option<Child>,
}

impl Drop for Broker {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = send(
            &self.socket,
            &json!({"op": "stop"}),
            Duration::from_secs(10),
        );
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(15) {
                let _ = child.kill();
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Regular files under `roots` whose bytes contain `marker`, skipping `skip`.
fn files_with(roots: &[PathBuf], skip: &[PathBuf], marker: &[u8]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in roots {
        for entry in walkdir::WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .flatten()
        {
            if !entry.file_type().is_file() || skip.iter().any(|s| s == entry.path()) {
                continue;
            }
            if let Ok(bytes) = fs::read(entry.path()) {
                if bytes.windows(marker.len()).any(|w| w == marker) {
                    found.push(entry.path().to_path_buf());
                }
            }
        }
    }
    found
}

/// Scans `roots` until stopped so transient files are caught too; hits name the case that ran.
struct Watcher {
    stop: Arc<AtomicBool>,
    /// Completed scans; `settle` waits on it so a hit carries the case it happened in.
    passes: Arc<std::sync::atomic::AtomicUsize>,
    case: Arc<Mutex<String>>,
    hits: Arc<Mutex<Vec<String>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Watcher {
    fn start(roots: Vec<PathBuf>, skip: Vec<PathBuf>, marker: String) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let passes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let case = Arc::new(Mutex::new(String::from("setup")));
        let hits = Arc::new(Mutex::new(Vec::new()));
        let thread = {
            let (stop, passes, case, hits) =
                (stop.clone(), passes.clone(), case.clone(), hits.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let label = case.lock().unwrap().clone();
                    for path in files_with(&roots, &skip, marker.as_bytes()) {
                        let hit = format!("{label}: {}", path.display());
                        let mut hits = hits.lock().unwrap();
                        if !hits.contains(&hit) {
                            hits.push(hit);
                        }
                    }
                    passes.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                }
            })
        };
        Self {
            stop,
            passes,
            case,
            hits,
            thread: Some(thread),
        }
    }

    fn set_case(&self, name: &str) {
        *self.case.lock().unwrap() = name.to_string();
    }

    /// Waits until a scan has started and finished since the call.
    fn settle(&self) {
        let start = self.passes.load(Ordering::SeqCst);
        while self.passes.load(Ordering::SeqCst) < start + 2 {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn finish(mut self) -> Vec<String> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().unwrap();
        }
        self.hits.lock().unwrap().clone()
    }
}

/// The companion plugin's tree: every script carries `studio/<instance path>.luau`.
fn plugin_tree(scripts: &[(String, String)]) -> Value {
    fn insert(node: &mut Value, segments: &[&str], prefix: &str, class: &str) {
        let name = segments[0];
        let path = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        let children = node["Children"].as_array_mut().unwrap();
        let index = match children.iter().position(|c| c["Name"] == name) {
            Some(i) => i,
            None => {
                let leaf = segments.len() == 1;
                let class_name = if leaf {
                    class
                } else if prefix.is_empty() {
                    name
                } else {
                    "Folder"
                };
                children.push(json!({
                    "Name": name, "ClassName": class_name,
                    "FilePaths": if leaf { json!([format!("studio/{path}.luau")]) } else { json!([]) },
                    "Children": [],
                }));
                children.len() - 1
            }
        };
        if segments.len() > 1 {
            insert(&mut children[index], &segments[1..], &path, class);
        }
    }
    let mut root =
        json!({"Name": "Game", "ClassName": "DataModel", "FilePaths": [], "Children": []});
    for (path, class) in scripts {
        let segments: Vec<&str> = path.split('/').collect();
        insert(&mut root, &segments, "", class);
    }
    json!({"tree": root})
}

fn connect_plugin(place: u64, scripts: &[(String, String)]) {
    let place_port = port(place);
    let start = Instant::now();
    while probe_info(place_port, Duration::from_millis(300)).is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "server never listened"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(plugin_tree(scripts).to_string().as_bytes())
        .unwrap();
    let response = reqwest::blocking::Client::new()
        .post(format!("http://127.0.0.1:{place_port}/full"))
        .header("Content-Type", "application/json")
        .header("Content-Encoding", "gzip")
        .header("X-Luau-LSP-Client", "fake-plugin")
        .body(gz.finish().unwrap())
        .send()
        .unwrap();
    assert!(response.status().is_success(), "{:?}", response.text());
}

#[test]
fn studio_scripts_never_reach_the_filesystem() {
    if !SUPPORTED || !rblx_harness::gates::bundled_tool("lute").is_file() {
        println!("UNRUN|needs the custom luau-lsp build (macOS arm64) and tools/bin/lute");
        return;
    }
    let f = Sentinel::new();
    let skip = vec![f.home.join(".local/bin/luau-lsp")];
    let watcher = Watcher::start(
        vec![f.project.clone(), f.home.clone(), f.tmp.clone()],
        skip.clone(),
        f.marker.clone(),
    );

    // Control: a short-lived planted file is caught, so a transient copy would be too.
    watcher.set_case("control");
    watcher.settle();
    let planted = f.tmp.join("planted.txt");
    fs::write(&planted, &f.marker).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    fs::remove_file(&planted).unwrap();
    watcher.settle();
    watcher.set_case("setup");

    // An organized place, then the sentinel scripts beside the harness entries.
    let organized = f.run(cli(&["studio", "organize", "--place", "Lobby"]));
    assert_eq!(organized.0, Some(0), "{}", organized.2);
    let scripts = f.scripts();
    f.edit_state(|state| {
        let list = state["scripts"].as_array_mut().unwrap();
        for (path, class, source) in &scripts {
            list.push(json!({"path": path, "class": class, "source": source}));
        }
    });
    let digests: Vec<String> = ["ReplicatedStorage/Modules/Sentinel.spec", SENTINEL_PATH]
        .iter()
        .map(|p| digest(f.source(p).as_bytes()))
        .collect();
    let raw = format!(
        "HTB1\nR\tjest-1\tpass\t1\t0\t0\t-\nS\tReplicatedStorage/Modules/Sentinel.spec\t{}\nS\t{SENTINEL_PATH}\t{}\n",
        digests[0], digests[1]
    );
    let log =
        rblx_harness::buffer::encode_records(raw.as_bytes(), "SERVER", "JestDriver", "jest-1")
            .unwrap()
            .join("\n");
    fs::write(f.project.join("jest.log"), log).unwrap();
    fs::write(
        f.project.join("console.log"),
        "ReplicatedStorage.Modules.Sentinel:6: attempt to concatenate\nStack Begin\nScript 'ReplicatedStorage.Modules.Sentinel', Line 6\nStack End\n",
    )
    .unwrap();

    // The broker and its luau-lsp child run for every case; the plugin posts the tree.
    let broker = f.start_broker();
    let tree: Vec<(String, String)> = f.state()["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["path"].as_str().unwrap().to_string(),
                s["class"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let first = send(
        &f.socket(),
        &json!({"op": "query", "tool": "diagnostics", "args": {"place": "Lobby"}}),
        Duration::from_secs(120),
    );
    connect_plugin(LOBBY, &tree);
    assert!(first.is_ok(), "{first:?}");
    // A baseline in broker memory for `inspect diff --studio`, then a Studio edit after it.
    let taken = send(
        &f.socket(),
        &json!({"op": "snapshot", "key": "lease-1"}),
        Duration::from_secs(120),
    )
    .unwrap();
    assert_eq!(taken["places"][0]["status"], "taken", "{taken}");
    let marker = f.marker.clone();
    f.edit_state(|state| {
        for script in state["scripts"].as_array_mut().unwrap() {
            if script["path"] == "ServerScriptService/Modules/SentinelUser" {
                let text = script["source"]
                    .as_str()
                    .unwrap()
                    .replace(" user\n", &format!(" user {marker} edited\n"));
                script["source"] = json!(text);
            }
            if script["path"] == "ServerScriptService/Modules/SentinelDraft" {
                let text = script["source"].as_str().unwrap();
                script["editor"] = json!(format!("{text}-- {marker} draft\n"));
            }
        }
    });

    let mut failures = Vec::new();
    let mut echoed = Vec::new();
    for (name, make, accept) in COMMANDS {
        watcher.set_case(name);
        let calls_before = f.state()["calls"].as_array().map_or(0, Vec::len);
        let (code, result, shown) = f.run(make(&f));
        let accepted = match accept {
            Accept::Codes(codes) => code.is_some_and(|c| codes.contains(&c)),
            Accept::Mcp { error_ok } => *error_ok || result["isError"] != true,
        };
        if !accepted {
            failures.push(format!("{name}: exit {code:?}: {shown}"));
        }
        if shown.contains(&f.marker) {
            echoed.push(*name);
        }
        let calls_after = f.state()["calls"].as_array().map_or(0, Vec::len);
        println!(
            "case|{name}|exit={code:?}|studio_calls={}",
            calls_after - calls_before
        );
    }
    drop(broker);
    let (control, mut hits): (Vec<String>, Vec<String>) = watcher
        .finish()
        .into_iter()
        .partition(|h| h.starts_with("control: "));
    assert_eq!(
        control.len(),
        1,
        "the watcher missed the planted file: {control:?}"
    );
    for path in files_with(
        &[f.project.clone(), f.home.clone(), f.tmp.clone()],
        &skip,
        f.marker.as_bytes(),
    ) {
        hits.push(format!("after: {}", path.display()));
    }
    assert!(
        failures.is_empty(),
        "commands did not run as expected:\n{}",
        failures.join("\n")
    );
    // Script text did reach the harness: the Studio diff shows the edited sentinel line.
    println!("echoed|{}", echoed.join(","));
    assert!(echoed.contains(&"inspect diff --studio"), "{echoed:?}");
    assert!(echoed.contains(&"read_script"), "{echoed:?}");
    assert!(echoed.contains(&"inspect diff --studio --drafts"), "{echoed:?}");
    assert!(echoed.contains(&"search_scripts (context)"), "{echoed:?}");
    assert!(
        hits.is_empty(),
        "Studio script text reached the filesystem:\n{}",
        hits.join("\n")
    );
    // The writes reached Studio, so the commands above held and changed the sentinel scripts.
    let sentinel = f.source(SENTINEL_PATH);
    assert!(sentinel.contains("tostring(count)"), "{sentinel}");
    assert!(sentinel.contains("Returns the marker text."), "{sentinel}");
    let spec = f.source("ReplicatedStorage/Modules/Sentinel.spec");
    assert!(spec.contains("edited spec"), "{spec}");
    assert!(sentinel.contains(&f.marker), "{sentinel}");
}

// ---------------------------------------------------------------------------------------------
// Guard 3: project file guard and pre-commit hook

fn git(root: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .current_dir(root)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "-c",
            "user.name=guard",
            "-c",
            "user.email=guard@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn file_guard_and_pre_commit_hook_reject_script_files() {
    use rblx_harness::guards::{install_precommit_with, project_files, Precommit};
    let _api: fn(&Path) -> anyhow::Result<()> = rblx_harness::guards::install_precommit;

    // `check project`'s rule: every forbidden kind outside the submodule and dot folders.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for (path, body) in [
        ("manifest.json", "{}"),
        ("README.md", "# Game\n"),
        ("rblx-harness/src/Kept.luau", "return 1\n"),
        (".agents/cache/Kept.rbxm", ""),
    ] {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), body).unwrap();
    }
    assert!(
        project_files(&root).is_empty(),
        "{:?}",
        project_files(&root)
    );
    let forbidden = [
        "a.lua",
        "src/b.luau",
        "Model.rbxm",
        "Model.rbxmx",
        "Place.rbxl",
        "Place.rbxlx",
        "sourcemap.json",
        "default.project.json",
    ];
    for path in forbidden {
        fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
        fs::write(root.join(path), "x").unwrap();
    }
    let mut expected: Vec<String> = forbidden.iter().map(|s| s.to_string()).collect();
    expected.sort();
    let mut found = project_files(&root);
    found.sort();
    assert_eq!(found, expected);

    // Outside a repository root nothing is installed.
    assert_eq!(
        install_precommit_with(&root, Path::new(BIN)).unwrap(),
        Precommit::NoRepository
    );

    // The hook chains an existing user hook and blocks staged script files.
    let repo = tempfile::tempdir().unwrap();
    let repo = repo.path().canonicalize().unwrap();
    assert!(git(&repo, &["init", "-q"]).status.success());
    let hooks = repo.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    executable(
        &hooks.join("pre-commit"),
        "#!/bin/sh\necho ran >> \"$(git rev-parse --git-dir)/user-hook-ran\"\n",
    );
    match install_precommit_with(&repo, Path::new(BIN)).unwrap() {
        Precommit::Installed { chained, .. } => assert!(chained),
        other => panic!("{other:?}"),
    }
    assert!(hooks.join("pre-commit.local").is_file());
    assert!(matches!(
        install_precommit_with(&repo, Path::new(BIN)).unwrap(),
        Precommit::Current { .. }
    ));
    // Lines a user adds around the guard block survive a reinstall.
    let hook_path = hooks.join("pre-commit");
    let noted = fs::read_to_string(&hook_path)
        .unwrap()
        .replacen("#!/bin/sh\n", "#!/bin/sh\n# team note\n", 1);
    fs::write(&hook_path, &noted).unwrap();
    assert!(matches!(
        install_precommit_with(&repo, Path::new(BIN)).unwrap(),
        Precommit::Current { .. }
    ));
    assert_eq!(fs::read_to_string(&hook_path).unwrap(), noted);
    for (path, body) in [
        ("README.md", "# Game\n"),
        ("rblx-harness/Kept.luau", "return 1\n"),
        ("src/Server.luau", "print(1)\n"),
        ("Place.rbxl", "x"),
    ] {
        fs::create_dir_all(repo.join(path).parent().unwrap()).unwrap();
        fs::write(repo.join(path), body).unwrap();
    }
    assert!(git(&repo, &["add", "."]).status.success());
    let blocked = git(&repo, &["commit", "-q", "-m", "scripts"]);
    assert!(!blocked.status.success(), "{}", text(&blocked));
    let report = text(&blocked);
    assert!(report.contains("file guard: src/Server.luau"), "{report}");
    assert!(report.contains("file guard: Place.rbxl"), "{report}");
    assert!(!report.contains("Kept.luau"), "{report}");
    assert!(
        repo.join(".git/user-hook-ran").is_file(),
        "the user hook ran first"
    );

    // Without the forbidden files the same commit passes.
    assert!(git(
        &repo,
        &["rm", "-q", "--cached", "src/Server.luau", "Place.rbxl"]
    )
    .status
    .success());
    let passed = git(&repo, &["commit", "-q", "-m", "docs"]);
    assert!(passed.status.success(), "{}", text(&passed));

    // A failing user hook still blocks before the guard runs.
    executable(&hooks.join("pre-commit.local"), "#!/bin/sh\nexit 3\n");
    fs::write(repo.join("README.md"), "# Game 2\n").unwrap();
    assert!(git(&repo, &["add", "README.md"]).status.success());
    assert!(!git(&repo, &["commit", "-q", "-m", "x"]).status.success());

    // Studio-mode setup installs the hook into a project repository.
    let project = tempfile::tempdir().unwrap();
    let project = project.path().canonicalize().unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(SOURCE, project.join("rblx-harness")).unwrap();
    fs::write(
        project.join("manifest.json"),
        r#"{"schema":1,"places":["Lobby"],"assets":[],"services":"none","controllers":"none"}"#,
    )
    .unwrap();
    assert!(git(&project, &["init", "-q"]).status.success());
    let home = tempfile::tempdir().unwrap();
    let setup = Command::new(BIN)
        .arg("--root")
        .arg(&project)
        .args([
            "setup",
            "--project",
            project.to_str().unwrap(),
            "--from-state",
        ])
        .env("RBLX_HARNESS_TESTING", "1")
        .env("HOME", home.path())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(setup.status.success(), "{}", text(&setup));
    assert!(
        text(&setup).contains("precommit|INSTALLED|file guard"),
        "{}",
        text(&setup)
    );
    let hook = fs::read_to_string(project.join(".git/hooks/pre-commit")).unwrap();
    assert!(hook.contains("hook pre-commit"), "{hook}");
}

// ---------------------------------------------------------------------------------------------
// Guard 4: place guard

struct Place {
    _dir: tempfile::TempDir,
    state: PathBuf,
}

impl Place {
    fn new(studio: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("studio.json");
        let value = json!({"place_id": 4242, "studios": [studio],
            "scripts": [{"path": "ReplicatedStorage/Shop", "class": "ModuleScript", "source": "return 1\n"}]});
        fs::write(&state, value.to_string()).unwrap();
        Self { _dir: dir, state }
    }

    fn cmd(&self) -> String {
        format!(
            "/usr/bin/python3 '{}' '{}'",
            Path::new(SOURCE)
                .join("tests/fixtures/guards/fake_studio.py")
                .display(),
            self.state.display()
        )
    }

    fn state(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    fn writes(&self) -> usize {
        self.state()["calls"].as_array().map_or(0, |calls| {
            calls
                .iter()
                .filter(|c| {
                    c.as_str()
                        .is_some_and(|c| c.starts_with("commit") || c == "transfer")
                })
                .count()
        })
    }

    fn source(&self) -> String {
        self.state()["scripts"][0]["source"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn harness(&self, args: &[&str], stdin: Option<&str>) -> Output {
        let mut child = Command::new(BIN)
            .arg("--root")
            .arg(self._dir.path())
            .args(args)
            .args(["--studio-id", "fake", "--mcp-cmd", &self.cmd()])
            .env("RBLX_HARNESS_TESTING", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        if let Some(stdin) = stdin {
            input.write_all(stdin.as_bytes()).unwrap();
        }
        drop(input);
        child.wait_with_output().unwrap()
    }
}

fn shop_edit() -> BatchEntry {
    BatchEntry {
        instance_path: "ReplicatedStorage/Shop".into(),
        expected_digest: Some(digest(b"return 1\n")),
        new_text: "return 2\n".into(),
        create: None,
    }
}

#[test]
fn studio_writes_refuse_local_and_unsaved_places() {
    let local = json!({"id": "fake", "name": "a.rbxl", "mode": "Edit", "placeId": 4242,
        "file": "/Users/me/a.rbxl", "persistedToCloud": false});
    let unsaved = json!({"id": "fake", "name": "Place1", "mode": "Edit", "placeId": 4242,
        "persistedToCloud": false});
    let cloud = json!({"id": "fake", "name": "Game", "mode": "Edit", "placeId": 4242,
        "persistedToCloud": true});

    for (studio, cause) in [(&local, "local-place"), (&unsaved, "unsaved-place")] {
        let place = Place::new(studio.clone());
        // The batch writer behind types, data-write, boilerplate, persist, organize and lsp_edit.
        let mut rpc = StudioRpc::new(Some(&place.cmd()), 10).unwrap();
        rpc.set_target("fake");
        let error = rpc.apply_batch(&[shop_edit()]).unwrap_err().to_string();
        assert!(error.starts_with(cause), "{error}");
        // Non-batch writes: package transfers and organize's pushes.
        let error = rpc
            .execute_write("return 1", "fake")
            .unwrap_err()
            .to_string();
        assert!(error.starts_with(cause), "{error}");
        drop(rpc);
        // Reads still work against the same place.
        let mut rpc = StudioRpc::new(Some(&place.cmd()), 10).unwrap();
        rpc.set_target("fake");
        assert!(rpc.read_digests(&["ReplicatedStorage/Shop".into()]).is_ok());
        drop(rpc);

        let pairs = r#"[{"find": "return 1", "replace": "return 3"}]"#;
        let persist = place.harness(
            &[
                "studio",
                "source",
                "persist",
                "--path",
                r#"["ReplicatedStorage","Shop"]"#,
                "--expected-digest",
                &digest(b"return 1\n"),
                "--pairs",
                "-",
            ],
            Some(pairs),
        );
        assert_ne!(persist.status.code(), Some(0), "{}", text(&persist));
        assert!(text(&persist).contains(cause), "{}", text(&persist));
        let push = place.harness(
            &[
                "packages",
                "push",
                "TestSupport",
                "--parent",
                "ReplicatedStorage",
            ],
            None,
        );
        assert_ne!(push.status.code(), Some(0), "{}", text(&push));
        assert!(text(&push).contains(cause), "{}", text(&push));
        assert_eq!(place.writes(), 0, "{cause}: nothing was written");
        assert_eq!(place.source(), "return 1\n");
    }

    // A cloud-saved place takes the same writes.
    let place = Place::new(cloud);
    let mut rpc = StudioRpc::new(Some(&place.cmd()), 10).unwrap();
    rpc.set_target("fake");
    let result = rpc.apply_batch(&[shop_edit()]).unwrap();
    assert_eq!(result.status, BatchStatus::Committed);
    assert_eq!(place.source(), "return 2\n");
    drop(rpc);
    let pairs = r#"[{"find": "return 2", "replace": "return 3"}]"#;
    let persist = place.harness(
        &[
            "studio",
            "source",
            "persist",
            "--path",
            r#"["ReplicatedStorage","Shop"]"#,
            "--expected-digest",
            &digest(b"return 2\n"),
            "--pairs",
            "-",
        ],
        Some(pairs),
    );
    assert_eq!(persist.status.code(), Some(0), "{}", text(&persist));
    assert_eq!(place.source(), "return 3\n");

    // A target missing from the Studio list is refused too.
    let mut rpc = StudioRpc::new(Some(&place.cmd()), 10).unwrap();
    rpc.set_target("other");
    let error = rpc.apply_batch(&[shop_edit()]).unwrap_err().to_string();
    assert!(error.starts_with("unknown-studio"), "{error}");
}

// ---------------------------------------------------------------------------------------------
// Guard 5: multi_edit replace_all remnants

fn replace_all_event(old: &str, new: &str) -> String {
    json!({"hook_event_name": "PostToolUse",
        "tool_name": "mcp__Roblox_Studio__multi_edit",
        "tool_input": {"file_path": "game.ReplicatedStorage.Shop", "studio_id": "fake",
                       "datamodel_type": "Edit",
                       "edits": [{"old_string": old, "new_string": new, "replace_all": true}]}})
    .to_string()
}

#[test]
fn multi_edit_hook_blocks_replace_all_remnants() {
    let place = Place::new(json!({"id": "fake", "name": "Game", "mode": "Edit",
        "placeId": 4242, "persistedToCloud": true}));
    // Studio's replace_all renamed the stored source but left the editor draft untouched.
    let mut state = place.state();
    state["scripts"][0]["source"] = json!("return {Schema.num, Schema.num, barToken}\n");
    state["scripts"][0]["editor"] = json!("return {Schema.number, Schema.number, barToken}\n");
    fs::write(&place.state, state.to_string()).unwrap();

    let out = place.harness(
        &["check", "studio", "--changed"],
        Some(&replace_all_event("Schema.number", "Schema.num")),
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let hook: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(hook["decision"], "block", "{hook}");
    let reason = hook["reason"].as_str().unwrap();
    assert!(
        reason.contains(
            "ReplicatedStorage/Shop: `Schema.number` left 0 in stored source, 2 in editor draft"
        ),
        "{reason}"
    );

    // A dot-free rename that replaced every match passes this check.
    let out = place.harness(
        &["check", "studio", "--changed"],
        Some(&replace_all_event("fooToken", "barToken")),
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(!text(&out).contains("replace_all left"), "{}", text(&out));
}
