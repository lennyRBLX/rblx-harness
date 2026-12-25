//! `check studio` against the session baseline, the shared instance-path grammar, answers
//! during Play, per-script summaries, invariants and `HarnessBackup` subtrees. Each test runs
//! the real custom luau-lsp behind its own broker, a fake companion plugin and the guards fake
//! Studio.
use flate2::{write::GzEncoder, Compression};
use rblx_harness::lsp::{port, probe_info, send, BrokerFiles};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");
const SUPPORTED: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

/// Ports 27581 to 27586, apart from the other broker tests.
const BASELINE_PLACE: u64 = 12768 * 13 + 7581;
const MISSING_PLACE: u64 = 12768 * 13 + 7582;
const PLAY_PLACE: u64 = 12768 * 13 + 7583;
const SUMMARY_PLACE: u64 = 12768 * 13 + 7584;
const BACKUP_PLACE: u64 = 12768 * 13 + 7585;
const INVARIANT_PLACE: u64 = 12768 * 13 + 7586;

fn ready() -> bool {
    let lute = Path::new(SOURCE).join("tools/bin/lute");
    if !SUPPORTED || !lute.is_file() {
        println!("UNRUN|needs the custom luau-lsp build (macOS arm64) and tools/bin/lute");
        return false;
    }
    true
}

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    project: PathBuf,
    state: PathBuf,
    wrapper: PathBuf,
    place: u64,
}

impl Fixture {
    fn new(place: u64, scripts: &[(&str, &str, &str)]) -> Self {
        // Not canonicalized: the broker socket path must stay within the Unix limit.
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("h");
        let project = tmp.path().join("p");
        fs::create_dir_all(home.join(".local/bin")).unwrap();
        fs::create_dir_all(&project).unwrap();
        let lsp = home.join(".local/bin/luau-lsp");
        fs::copy(Path::new(SOURCE).join("tools/luau-lsp/luau-lsp"), &lsp).unwrap();
        executable(&lsp);
        // Style and correctness rules read the API globals cache; a stub keeps them offline.
        let cache = home.join(".cache/harness");
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            cache.join("api_globals.luau"),
            r#"return { services = { "Players", "ReplicatedStorage", "RunService", "ServerScriptService", "ServerStorage", "Workspace" } }"#,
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
        manifest["places"] = json!(["Lobby"]);
        fs::write(project.join("manifest.json"), manifest.to_string()).unwrap();
        fs::write(
            project.join("AGENTS.md"),
            format!("# Game\n\n## places\n\nLobby|{place}\n"),
        )
        .unwrap();
        fs::write(project.join(".roblox"), "").unwrap();
        let state = tmp.path().join("studio.json");
        let wrapper = tmp.path().join("studio.sh");
        fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nexec /usr/bin/python3 '{}' '{}'\n",
                Path::new(SOURCE)
                    .join("tests/fixtures/guards/fake_studio.py")
                    .display(),
                state.display()
            ),
        )
        .unwrap();
        executable(&wrapper);
        let fixture = Self {
            _tmp: tmp,
            home,
            project,
            state,
            wrapper,
            place,
        };
        fixture.write_state(&json!({
            "place_id": place,
            "scripts": scripts.iter().map(|(path, class, source)| {
                json!({"path": path, "class": class, "source": source})
            }).collect::<Vec<_>>(),
            "instances": [],
        }));
        fixture
    }

    fn write_state(&self, value: &Value) {
        fs::write(&self.state, value.to_string()).unwrap();
    }

    fn edit_state(&self, edit: impl FnOnce(&mut Value)) {
        let mut state: Value =
            serde_json::from_str(&fs::read_to_string(&self.state).unwrap()).unwrap();
        edit(&mut state);
        self.write_state(&state);
    }

    fn set_source(&self, path: &str, source: &str) {
        self.edit_state(|state| {
            for script in state["scripts"].as_array_mut().unwrap() {
                if script["path"] == path {
                    script["source"] = json!(source);
                }
            }
        });
    }

    fn command(&self) -> Command {
        let mut command = Command::new(BIN);
        command
            .env("HOME", &self.home)
            .env("ROBLOX_STUDIO_MCP", &self.wrapper)
            .env("CLAUDE_CODE_SESSION_ID", "sec1-a-session")
            .env_remove("CODEX_THREAD_ID")
            .env_remove("RBLX_HARNESS_TESTING")
            .current_dir(&self.project)
            .arg("--root")
            .arg(&self.project);
        command
    }

    fn socket(&self) -> PathBuf {
        BrokerFiles::new(&self.home, &self.project).unwrap().socket
    }

    /// Starts the broker and connects the fake plugin with `scripts`' tree.
    fn start(&self, scripts: &[(&str, &str, &str)]) -> Running {
        let child = self
            .command()
            .args(["lsp", "serve", "--idle-seconds", "300"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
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
                "broker did not answer"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        let running = Running {
            socket: self.socket(),
            child: Some(child),
        };
        connect_plugin(self.place, scripts);
        running
    }

    fn snapshot(&self, key: &str) {
        let taken = send(
            &self.socket(),
            &json!({"op": "snapshot", "key": key}),
            Duration::from_secs(120),
        )
        .unwrap();
        assert_eq!(taken["places"][0]["status"], "taken", "{taken}");
    }

    /// Runs the CLI; returns the exit code and stdout parsed as JSON.
    fn run(&self, args: &[&str], stdin: Option<&str>) -> (Option<i32>, Value, String) {
        let mut child = self
            .command()
            .args(args)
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
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        (out.status.code(), value, text)
    }

    fn check(&self, extra: &[&str]) -> (Option<i32>, Value, String) {
        let mut args = vec!["check", "studio", "--studio-id", "fake", "--json"];
        args.extend_from_slice(extra);
        self.run(&args, None)
    }

    /// The default text output of `check studio`.
    fn check_text(&self, extra: &[&str]) -> (Option<i32>, String) {
        let mut args = vec!["check", "studio", "--studio-id", "fake"];
        args.extend_from_slice(extra);
        let (code, _, text) = self.run(&args, None);
        (code, text)
    }

    /// The hook's answer to an edit of `SERVER` in session `sec1-a-session`.
    fn hook(&self) -> Value {
        let event = json!({"hook_event_name": "PostToolUse", "session_id": "sec1-a-session",
            "tool_name": "mcp__Roblox_Studio__multi_edit",
            "tool_input": {"file_path": "game.ServerScriptService.Server", "studio_id": "fake",
                           "datamodel_type": "Edit", "edits": []}});
        let (code, answer, text) =
            self.run(&["check", "studio", "--changed"], Some(&event.to_string()));
        assert_eq!(code, Some(0), "{text}");
        answer
    }
}

fn executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A broker process that is stopped when the test ends, pass or fail.
struct Running {
    socket: PathBuf,
    child: Option<Child>,
}

impl Drop for Running {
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

/// The companion plugin's tree: every script carries `studio/<instance path>.luau`.
fn plugin_tree(scripts: &[(&str, &str, &str)]) -> Value {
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
    for (path, class, _) in scripts {
        let segments: Vec<&str> = path.split('/').collect();
        insert(&mut root, &segments, "", class);
    }
    json!({"tree": root})
}

fn connect_plugin(place: u64, scripts: &[(&str, &str, &str)]) {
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

/// Every finding of a `check studio` report: language-server items and rule findings, as
/// `(id or code, new)`.
fn findings(report: &Value) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for item in report["lsp"]["items"].as_array().into_iter().flatten() {
        out.push((format!("lsp:{}", item["code"]), item["new"].clone()));
    }
    for family in report["rules"].as_array().into_iter().flatten() {
        for f in family["findings"].as_array().into_iter().flatten() {
            out.push((f["id"].as_str().unwrap_or("").to_string(), f["new"].clone()));
        }
    }
    out
}

const OLD_ERROR: &str = "--!strict\nlocal count: number = \"one\"\nprint(count)\n";
const SERVER: &str = "ServerScriptService/Server";

#[test]
fn baseline_findings() {
    if !ready() {
        return;
    }
    let scripts = [(SERVER, "Script", OLD_ERROR)];
    let f = Fixture::new(BASELINE_PLACE, &scripts);
    let _broker = f.start(&scripts);
    f.snapshot("sec1-a-session");

    // The edit adds one over-wide comment line; the type error was there before.
    let wide = format!("{OLD_ERROR}-- {}\n", "wide ".repeat(30).trim_end());
    f.set_source(SERVER, &wide);
    let (code, report, text) = f.check(&["--path", SERVER]);
    let all = findings(&report);
    let new: Vec<&(String, Value)> = all.iter().filter(|(_, new)| *new != false).collect();
    assert_eq!(new.len(), 1, "{text}");
    assert_eq!(new[0].0, "WRIT38", "{text}");
    assert_eq!(report["lsp"]["errors"], 1, "{text}");
    assert_eq!(report["lsp"]["items"][0]["new"], false, "{text}");
    assert_eq!(report["status"], "blocked", "{text}");
    assert_eq!(report["blocked"], true, "{text}");
    assert_eq!(code, Some(2), "{text}");
    assert_eq!(report["baseline"]["status"], "held", "{text}");
    assert!(
        report["baseline"]["errors"].as_u64().unwrap() >= 1,
        "{text}"
    );

    // The default output: one row per script, one per new finding, then the types line.
    let (code, text) = f.check_text(&["--path", SERVER]);
    assert_eq!(code, Some(2), "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    let old = &report["baseline"]["errors"];
    let row = format!("{SERVER}|blocked|new_errors=1|old_errors={old}|advisories=0");
    assert_eq!(lines[0], row, "{text}");
    assert!(lines[1].starts_with("ServerScriptService/Server:4:"), "{text}");
    assert!(lines[1].contains(" error WRIT38 "), "{text}");
    assert!(
        lines[2].starts_with("types: checked|new_errors=0|old_errors=1|warnings=0"),
        "{text}"
    );

    // --new-only drops the old rows.
    let (_, only, text) = f.check(&["--path", SERVER, "--new-only"]);
    assert!(
        findings(&only).iter().all(|(_, new)| *new == true),
        "{text}"
    );
    assert_eq!(findings(&only).len(), 1, "{text}");

    // The hook names the new line and counts the old ones.
    let answer = f.hook();
    assert_eq!(answer["decision"], "block", "{answer}");
    let context = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.contains("WRIT38"), "{context}");
    assert!(context.contains("pre-existing"), "{context}");
    assert!(!context.contains("error Type"), "{context}");

    // A new advisory finding alone does not block.
    let advisory = "--!strict\nlocal count: number = \"one\"\n-- Previously this printed twice.\nprint(count)\n";
    f.set_source(SERVER, advisory);
    let (code, report, text) = f.check(&["--path", SERVER]);
    let all = findings(&report);
    assert!(
        all.iter().any(|(id, new)| id == "WRIT57" && *new == true),
        "{text}"
    );
    assert_eq!(report["status"], "clear", "{text}");
    assert_eq!(report["blocked"], false, "{text}");
    assert_eq!(code, Some(0), "{text}");
    // The hook answers nothing on a clear run. Beside a new error it gives the advisory once
    // for its line, wherever later edits move that line.
    assert_eq!(f.hook(), json!({}));
    let context = |answer: &Value| -> String {
        assert_eq!(answer["decision"], "block", "{answer}");
        answer["reason"].as_str().unwrap().to_string()
    };
    let wide = "wide ".repeat(30);
    f.set_source(SERVER, &format!("{advisory}-- {}\n", wide.trim_end()));
    let first = context(&f.hook());
    assert!(first.contains("WRIT38") && first.contains("WRIT57"), "{first}");
    let moved = advisory.replace("--!strict\n", "--!strict\n-- One more line.\n");
    f.set_source(SERVER, &format!("{moved}-- {}\n", wide.trim_end()));
    let second = context(&f.hook());
    assert!(second.contains("WRIT38") && !second.contains("WRIT57"), "{second}");
    f.set_source(SERVER, advisory);

    // A plain run and the hook include the performance family. A per-frame cost is an advisory:
    // the run exits 0 and the script stays clear.
    let costly = "--!strict\nlocal count: number = \"one\"\n\nconst RunService = game:GetService(\"RunService\")\n\n-- Previously this printed twice.\nprint(count)\nRunService.Heartbeat:Connect(function()\n\tdebug.profilebegin(\"Server.update.Sum\")\n\tprint(count)\n\tdebug.profileend()\nend)\n";
    f.set_source(SERVER, costly);
    let (code, text) = f.check_text(&["--path", SERVER]);
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.starts_with(&format!("{SERVER}|clear|new_errors=0|old_errors={old}|advisories=2\n")),
        "{text}"
    );
    assert_eq!(text.matches(" advisory OPT27 ").count(), 1, "{text}");
    let (code, report, text) = f.check(&["--path", SERVER]);
    assert_eq!(code, Some(0), "{text}");
    assert_eq!((&report["status"], &report["blocked"]), (&json!("clear"), &json!(false)), "{text}");
    f.set_source(SERVER, &format!("{costly}-- {}\n", wide.trim_end()));
    let beside = context(&f.hook());
    assert!(beside.contains("WRIT38") && beside.contains(" advisory OPT27 "), "{beside}");

    // OPT24 is the performance family's error. A pairing mistake that correctness and
    // performance both find is one error.
    f.set_source(SERVER, "local client = MicroProfiler.new()\nprint(client)\n");
    let (code, text) = f.check_text(&["--path", SERVER]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains(" error OPT24 "), "{text}");
    f.set_source(SERVER, "debug.profilebegin(\"Server.start.Sum\")\n");
    let (code, text) = f.check_text(&["--path", SERVER]);
    assert_eq!(code, Some(2), "{text}");
    assert_eq!(text.matches(" OPT20 ").count(), 1, "{text}");
    assert!(text.contains(" error OPT20 "), "{text}");
    f.set_source(SERVER, advisory);

    // lsp_diagnostics with new_only returns only new rows; the old error is counted.
    let (code, diagnostics, text) = f.run(
        &[
            "lsp",
            "query",
            "diagnostics",
            "--args",
            r#"{"paths":["ServerScriptService/Server"],"new_only":true,"baseline_keys":["sec1-a-session"]}"#,
        ],
        None,
    );
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(diagnostics["new_errors"], 0, "{text}");
    assert_eq!(diagnostics["baseline"]["errors"], 1, "{text}");
    assert_eq!(diagnostics["items"].as_array().unwrap().len(), 0, "{text}");
}

#[test]
fn missing_path() {
    if !ready() {
        return;
    }
    let live = "ServerScriptService/Tests/LIVE.X";
    let main = "ServerScriptService/Main";
    let scripts = [
        (live, "Script", "print(1)\n"),
        (main, "Script", "print(2)\n"),
    ];
    let f = Fixture::new(MISSING_PLACE, &scripts);
    let _broker = f.start(&scripts);
    // Old findings do not block, so the valid paths below report `clear`.
    f.snapshot("sec1-a-session");

    let (code, report, text) = f.check(&["--path", "ServerScriptService.Tests.LIVE.X"]);
    assert_eq!(code, Some(2), "{text}");
    assert_eq!(report["status"], "missing", "{text}");
    assert!(
        report["missing"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("bad-path:"),
        "{text}"
    );
    let (code, report, text) = f.check(&["--path", "ServerScriptService/Nothing"]);
    assert_eq!(code, Some(2), "{text}");
    assert_eq!(report["status"], "missing", "{text}");
    let (code, text) = f.check_text(&["--path", main, "--path", "ServerScriptService/Nothing"]);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.starts_with("ServerScriptService/Main|clear|new_errors=0|"), "{text}");
    assert!(text.contains("\nmissing ServerScriptService/Nothing: not-found:"), "{text}");
    assert!(text.contains("\ntypes: checked|"), "{text}");
    let (_, text) = f.check_text(&["--path", "ServerScriptService/Nothing"]);
    assert!(text.contains("types: not checked: no named script was found"), "{text}");

    let (code, report, text) = f.check(&["--path", main]);
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(report["status"], "clear", "{text}");
    assert_eq!(report["paths"], json!([main]), "{text}");
    // A JSON array reaches the dotted name; an unambiguous dot path resolves.
    let (code, report, text) = f.check(&[
        "--path",
        r#"["ServerScriptService","Tests","LIVE.X"]"#,
        "--path",
        "game.ServerScriptService.Main",
    ]);
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(report["paths"], json!([live, main]), "{text}");

    // A container stands for the scripts under it.
    let (code, report, text) = f.check(&["--path", "ServerScriptService.Tests"]);
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(report["paths"], json!([live]), "{text}");

    // The language-server tools share the grammar.
    let (code, diagnostics, text) = f.run(
        &[
            "lsp",
            "query",
            "diagnostics",
            "--args",
            r#"{"paths":["ServerScriptService.Main"]}"#,
        ],
        None,
    );
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(diagnostics["checked"], 1, "{text}");

    // Coord refuses a dot path it cannot resolve and reserves the resolved form of one it can.
    let git = Command::new("git")
        .args(["init", "-q"])
        .current_dir(&f.project)
        .status()
        .unwrap();
    assert!(git.success());
    let place = MISSING_PLACE.to_string();
    let root = f.project.to_string_lossy().into_owned();
    let (code, refused, text) = f.run(
        &[
            "coord",
            "begin",
            "--root",
            &root,
            "--owner",
            "agent-a",
            "--place-id",
            &place,
            "--instance",
            "ServerScriptService.Nothing.Here",
        ],
        None,
    );
    assert_eq!(code, Some(2), "{text}");
    assert_eq!(refused["state"], "refused", "{text}");
    let (code, owned, text) = f.run(
        &[
            "coord",
            "begin",
            "--root",
            &root,
            "--owner",
            "agent-a",
            "--place-id",
            &place,
            "--instance",
            "ServerScriptService.Main",
        ],
        None,
    );
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(owned["state"], "owned", "{text}");
    // The lease holds the `/` form: another owner's slash path to the same script conflicts.
    let (code, other, text) = f.run(
        &[
            "coord",
            "begin",
            "--root",
            &root,
            "--owner",
            "agent-b",
            "--place-id",
            &place,
            "--instance",
            "ServerScriptService/Main",
        ],
        None,
    );
    assert_eq!(code, Some(2), "{text}");
    assert_ne!(other["state"], "owned", "{text}");
}

#[test]
fn play_mode_stale() {
    if !ready() {
        return;
    }
    let scripts = [(SERVER, "Script", OLD_ERROR)];
    let f = Fixture::new(PLAY_PLACE, &scripts);
    let _broker = f.start(&scripts);
    let (_, edit, text) = f.run(&["lsp", "query", "diagnostics"], None);
    assert_eq!(edit["errors"], 1, "{text}");
    assert!(edit.get("stale").is_none(), "{text}");
    // An Edit-mode project check records the tree results.
    let (_, _, text) = f.run(&["check", "project"], None);
    assert!(text.contains("studio"), "{text}");

    // A two-client playtest: three windows share the PlaceId and play.
    f.edit_state(|state| {
        let studio = |id: &str| {
            json!({"id": id, "name": "Fixture", "mode": "Play", "placeId": PLAY_PLACE,
                   "active": id == "fake", "persistedToCloud": true})
        };
        state["studios"] = json!([studio("fake"), studio("client-1"), studio("client-2")]);
    });
    f.set_source(SERVER, "--!strict\nlocal count: number = 1\nprint(count)\n");
    let (code, playing, text) = f.run(&["lsp", "query", "diagnostics"], None);
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(playing["stale"], "play-mode-stale", "{text}");
    assert_eq!(
        playing["errors"], 1,
        "the last Edit snapshot answers: {text}"
    );

    let (_, report, text) = f.check(&["--path", SERVER]);
    assert_eq!(report["stale"], "play-mode-stale", "{text}");
    assert_eq!(report["lsp"]["errors"], 1, "{text}");

    let (_, _, text) = f.run(&["check", "project"], None);
    assert!(text.contains("studio:Lobby|PLAY-MODE-STALE|"), "{text}");
}

#[test]
fn check_studio_summary() {
    if !ready() {
        return;
    }
    let other = "ServerScriptService/Other";
    let scripts = [
        (SERVER, "Script", OLD_ERROR),
        (
            other,
            "Script",
            "--!strict\nlocal a: string = 1\nlocal b: string = 2\nprint(a, b)\n",
        ),
    ];
    let f = Fixture::new(SUMMARY_PLACE, &scripts);
    let _broker = f.start(&scripts);
    let (code, report, text) = f.check(&["--path", SERVER, "--path", other, "--summary"]);
    assert_eq!(code, Some(2), "{text}");
    let rows = report["scripts"].as_array().unwrap();
    let row = |path: &str| rows.iter().find(|r| r["path"] == path).cloned().unwrap();
    assert_eq!(row(SERVER)["lsp_errors"], 1, "{text}");
    assert_eq!(row(other)["lsp_errors"], 2, "{text}");
    assert!(report["lsp"].get("items").is_none(), "{text}");
    assert!(report["rules"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f.get("findings").is_none()));

    // As text, --summary keeps the script rows and the types line.
    let (code, text) = f.check_text(&["--path", SERVER, "--path", other, "--summary"]);
    assert_eq!(code, Some(2), "{text}");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert!(lines[0].starts_with("ServerScriptService/Other|blocked|new_errors="), "{text}");
    assert!(lines[1].starts_with("ServerScriptService/Server|blocked|new_errors="), "{text}");
    assert!(lines[2].starts_with("types: checked|new_errors=3|"), "{text}");
}

#[test]
fn harnessbackup_subtrees_are_skipped() {
    if !ready() {
        return;
    }
    let shop = "--!strict\nlocal Shop = {}\n\nfunction Shop.price(count: number): number\n\tlocal total = count * 3\n\treturn total + 1\nend\n\nreturn Shop\n";
    let live = "ServerScriptService/Services/Shop";
    let copy = "ServerStorage/Backups/Shop1/Shop";
    let scripts = [(live, "ModuleScript", shop), (copy, "ModuleScript", shop)];
    let f = Fixture::new(BACKUP_PLACE, &scripts);
    f.edit_state(|state| {
        state["instances"] = json!([{"path": "ServerStorage/Backups/Shop1", "class": "Folder",
                                     "attributes": {"HarnessBackup": false}}]);
    });
    let _broker = f.start(&scripts);
    let writ20 = |report: &Value| findings(report).iter().any(|(id, _)| id == "WRIT20");
    let (_, report, text) = f.check(&["--path", live, "--only", "style"]);
    assert!(
        writ20(&report),
        "the copy is a duplicate before it is a backup: {text}"
    );

    f.edit_state(|state| {
        state["instances"][0]["attributes"]["HarnessBackup"] = json!(true);
    });
    let (_, report, text) = f.check(&["--path", live, "--only", "style"]);
    assert!(!writ20(&report), "{text}");
    let (code, report, text) = f.check(&["--path", copy]);
    assert_eq!(code, Some(2), "{text}");
    assert!(
        report["missing"][0]["reason"]
            .as_str()
            .unwrap()
            .starts_with("backup:"),
        "{text}"
    );
    let (_, all, text) = f.run(&["lsp", "query", "diagnostics"], None);
    assert_eq!(all["checked"], 1, "the backup copy is not open: {text}");
}

#[test]
fn check_studio_invariants() {
    let f = Fixture::new(INVARIANT_PLACE, &[]);
    f.edit_state(|state| {
        state["scripts"] = json!([
            {"path": "ServerScriptService/Tests/LIVE.A", "class": "Script", "source": "", "enabled": false},
            {"path": "ServerScriptService/Tests/LIVE.B", "class": "Script", "source": "", "enabled": true},
        ]);
        state["instances"] = json!([
            {"path": "Workspace/Plants", "class": "Folder", "attributes": {}},
        ]);
    });
    let spec = json!({
        "mode": "Edit",
        "enabled": {"ServerScriptService/Tests/LIVE.A": false,
                    "[\"ServerScriptService\",\"Tests\",\"LIVE.B\"]": false},
        "counts": [{"path": "Workspace/Plants", "equals": 0}],
        "absent": ["Workspace/Fixture"],
    });
    let (code, report, text) = f.run(
        &[
            "check",
            "studio",
            "--studio-id",
            "fake",
            "--invariants",
            "-",
        ],
        Some(&spec.to_string()),
    );
    assert_eq!(code, Some(2), "{text}");
    assert_eq!(report["status"], "fail", "{text}");
    assert_eq!(report["failed"], 1, "{text}");
    let rows = report["invariants"].as_array().unwrap();
    assert_eq!(rows.len(), 5, "{text}");
    let failed: Vec<&Value> = rows.iter().filter(|r| r["pass"] != true).collect();
    assert_eq!(failed[0]["kind"], "enabled", "{text}");
    assert!(
        failed[0]["path"].as_str().unwrap().contains("LIVE.B"),
        "{text}"
    );
    assert_eq!(failed[0]["found"], true, "{text}");

    f.edit_state(|state| state["scripts"][1]["enabled"] = json!(false));
    let (code, report, text) = f.run(
        &[
            "check",
            "studio",
            "--studio-id",
            "fake",
            "--invariants",
            &spec.to_string(),
        ],
        None,
    );
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(report["status"], "pass", "{text}");

    // Mode in any case, property values, a settings object and names, from a project file.
    f.edit_state(|state| {
        state["settings"] = json!({"Network": {"IncomingReplicationLag": 0.2}});
        state["instances"] = json!([
            {"path": "Workspace/Plants", "class": "Folder", "attributes": {}},
            {"path": "Workspace/Plants/Fern", "class": "Part", "attributes": {},
             "properties": {"Anchored": true, "Transparency": f64::from(0.3_f32)}},
            {"path": "ReplicatedStorage/Old/__Probe", "class": "Folder", "attributes": {}},
        ]);
    });
    let mut spec = json!({
        "mode": "edit",
        "properties": {
            "Workspace/Plants/Fern": {"Anchored": true, "Transparency": 0.3},
            "settings/Network": {"IncomingReplicationLag": 0.2},
        },
        "absent_names": ["Gone", {"name": "__Probe", "under": "Workspace"}],
    });
    fs::create_dir_all(f.project.join("rounds")).unwrap();
    let file = |spec: &Value| {
        fs::write(f.project.join("rounds/edit.json"), spec.to_string()).unwrap();
        let args = ["check", "studio", "--studio-id", "fake", "--invariants", "rounds/edit.json"];
        f.run(&args, None)
    };
    let (code, report, text) = file(&spec);
    assert_eq!(code, Some(0), "{text}");
    assert_eq!(report["invariants"].as_array().unwrap().len(), 6, "{text}");

    spec["mode"] = json!("Play");
    spec["properties"] = json!({
        "settings/Network": {"IncomingReplicationLag": 0},
        "Workspace/Plants/Fern": {"Anchored": "true", "Nope": 1},
        "Workspace/Gone": {"Anchored": true},
    });
    spec["absent_names"] = json!(["__Probe", {"name": "Fern", "under": "Workspace/Gone"}]);
    let (code, report, text) = file(&spec);
    assert_eq!(code, Some(2), "{text}");
    assert_eq!(report["failed"], 7, "{text}");
    let rows = report["invariants"].as_array().unwrap();
    let row = |key: &str, value: &str| rows.iter().find(|r| r[key] == value).unwrap();
    assert_eq!(row("property", "IncomingReplicationLag")["found"], 0.2, "{text}");
    assert!(row("property", "Nope")["error"].is_string(), "{text}");
    assert_eq!(row("path", "Workspace/Gone")["found"], "missing", "{text}");
    let probe = row("name", "__Probe");
    assert_eq!(probe["found"], 1, "{text}");
    assert_eq!(probe["at"], json!(["ReplicatedStorage/Old/__Probe"]), "{text}");
    assert_eq!(row("name", "Fern")["found"], "missing", "{text}");

    let args = ["check", "studio", "--studio-id", "fake", "--invariants", "../outside.json"];
    let (code, _, text) = f.run(&args, None);
    assert_eq!(code, Some(2), "{text}");
    assert!(text.contains("project file"), "{text}");
}

#[test]
fn check_studio_invariants_probe_runs_under_lute() {
    let lute = rblx_harness::gates::bundled_tool("lute");
    if !lute.is_file() {
        println!("UNRUN|the invariants probe needs tools/bin/lute");
        return;
    }
    let mock = include_str!("fixtures/studio_link/lute_driver.luau");
    let driver = format!(
        "{}\nlocal function program(RequestJson)\n{}\n{}\nend\n{}",
        &mock[..mock.find("--@PROGRAM_READ").unwrap()],
        include_str!("../src/studio_link/common.luau"),
        include_str!("../src/checks/invariants.luau"),
        include_str!("fixtures/invariants_driver.luau"),
    );
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("driver.luau");
    fs::write(&script, driver).unwrap();
    let out = Command::new(lute).arg("run").arg(&script).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.contains("INVARIANTS_OK"), "{out:?}");
}
