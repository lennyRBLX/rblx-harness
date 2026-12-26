//! Test sessions, Studio processes and tagged windows, backups and checkpoints, models, attribute
//! removal and `--place`, against the fake StudioMCP in tests/fixtures/sec1_c.
#[path = "support/git.rs"]
mod git;

use base64::Engine;
use rblx_harness::lsp::{send, BrokerFiles};
use rbx_dom_weak::{types::Variant, InstanceBuilder, WeakDom};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/sec1_c").join(name)
}

struct Fake {
    dir: tempfile::TempDir,
    state: PathBuf,
}

impl Fake {
    fn new(state: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("studio.json");
        fs::write(&path, state.to_string()).unwrap();
        fs::create_dir_all(dir.path().join("project")).unwrap();
        Self { dir, state: path }
    }

    fn project(&self) -> PathBuf {
        self.dir.path().join("project")
    }

    fn cmd(&self) -> String {
        format!(
            "/usr/bin/python3 '{}' '{}'",
            fixture("fake_studio.py").display(),
            self.state.display()
        )
    }

    fn state(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    fn edit(&self, change: impl FnOnce(&mut Value)) {
        let mut state = self.state();
        change(&mut state);
        fs::write(&self.state, state.to_string()).unwrap();
    }

    fn node(&self, path: &str) -> Value {
        let state = self.state();
        state["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .chain(state["instances"].as_array().into_iter().flatten())
            .find(|n| n["path"] == path)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// Runs the harness in the project folder with `--mcp-cmd` appended.
    fn run(&self, args: &[&str]) -> (i32, Value, String) {
        let mut all: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        all.push("--mcp-cmd".into());
        all.push(self.cmd());
        run_in(&self.project(), &all)
    }

    fn run_with(&self, args: &[&str], extra: &[&str]) -> (i32, Value, String) {
        self.run(&[args, extra].concat())
    }

    fn listing(&self) -> PathBuf {
        self.dir.path().join("ps.txt")
    }

    fn titles(&self) -> PathBuf {
        self.dir.path().join("titles.txt")
    }

    /// Starts the project's window-tag broker over the fakes, in a temporary home with its own
    /// temporary folder.
    fn broker(&self) -> Broker {
        let home = self.dir.path();
        fs::create_dir_all(home.join("tmp")).unwrap();
        let lsp = home.join(".local/bin/luau-lsp");
        if !lsp.exists() {
            use std::os::unix::fs::PermissionsExt;
            fs::create_dir_all(lsp.parent().unwrap()).unwrap();
            fs::write(&lsp, "#!/bin/sh\nexit 1\n").unwrap();
            fs::set_permissions(&lsp, fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(self.project().join("AGENTS.md"), "# Game\n\n## places\n\nGame|7\n").unwrap();
        }
        let net = format!(
            "/usr/bin/python3 '{}' '{}'",
            fixture("fake_net.py").display(),
            self.state.display()
        );
        let child = harness(&self.project())
            .args(["lsp", "serve", "--idle-seconds", "120", "--studio-cmd", &self.cmd()])
            .args(["--ps-cmd", &proc_cmd(&self.listing(), None), "--net-cmd", &net])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let socket = BrokerFiles::new(home, &self.project()).unwrap().socket;
        let broker = Broker { child, socket };
        let start = Instant::now();
        while send(&broker.socket, &json!({"op": "ping"}), Duration::from_secs(5)).is_err() {
            assert!(start.elapsed() < Duration::from_secs(30), "broker did not answer");
            std::thread::sleep(Duration::from_millis(50));
        }
        broker
    }

    /// `studio sessions` over the fakes, with `extra` arguments.
    fn sessions(&self, extra: &[&str]) -> (i32, Value, String) {
        let mut args: Vec<String> = ["studio", "sessions"].map(str::to_string).to_vec();
        args.extend(extra.iter().map(|s| s.to_string()));
        let ps = proc_cmd(&self.listing(), None);
        args.extend(["--ps-cmd".into(), ps.clone(), "--kill-cmd".into(), ps]);
        args.extend(["--window-cmd".into(), window_cmd(&self.titles())]);
        run_in(&self.project(), &args)
    }

    /// The listed row of the process `pid`.
    fn row(&self, pid: u32) -> Value {
        let (code, out, text) = self.sessions(&[]);
        assert_eq!(code, 0, "{text}");
        let rows = out["processes"].as_array().unwrap();
        rows.iter().find(|p| p["pid"] == pid).cloned().unwrap_or(Value::Null)
    }

    fn tag(&self, pid: u32) -> String {
        let row = self.row(pid);
        row["tag"].as_str().unwrap_or_else(|| panic!("no tag: {row}")).to_string()
    }

    /// `studio window --tag <tag>` over the fakes.
    fn resize(&self, tag: &str) -> (i32, Value, String) {
        let args = ["studio", "window", "--tag", tag, "--size", "1280x720", "--window-cmd",
                    &window_cmd(&self.titles())].map(str::to_string);
        run_in(&self.project(), &args)
    }

    fn resizes(&self) -> String {
        fs::read_to_string(self.titles().with_extension("txt.log")).unwrap_or_default()
    }
}

struct Broker {
    child: Child,
    socket: PathBuf,
}

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = send(&self.socket, &json!({"op": "stop"}), Duration::from_secs(10));
        let start = Instant::now();
        while self.child.try_wait().is_ok_and(|s| s.is_none()) {
            if start.elapsed() > Duration::from_secs(15) {
                let _ = self.child.kill();
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// The harness in `dir` as the agent `agent`, with the folder above it as home and `tmp` there as
/// temporary folder.
fn harness(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
    command.current_dir(dir).env("CLAUDE_CODE_SESSION_ID", "agent").env_remove("CODEX_THREAD_ID");
    if let Some(home) = dir.parent().filter(|h| h.join("tmp").is_dir()) {
        command.env("HOME", home).env("TMPDIR", home.join("tmp"));
    }
    command
}

fn run_in(dir: &Path, args: &[String]) -> (i32, Value, String) {
    let output: Output = harness(dir)
        .args(args)
        .output()
        .expect("start harness");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let text = format!("{stdout}{}", String::from_utf8_lossy(&output.stderr));
    let value = stdout
        .lines()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok())
        .unwrap_or(Value::Null);
    (output.status.code().unwrap_or(-1), value, text)
}

fn session_state() -> Value {
    let script = |path: &str, class: &str, enabled: bool| {
        json!({"path": path, "class": class, "source": "return nil\n", "enabled": enabled})
    };
    json!({
        "place_id": 7,
        "studios": [{"id": "edit", "name": "Game", "mode": "Edit", "placeId": 7, "persistedToCloud": true}],
        "scripts": [
            script("ServerScriptService/Tests/LIVE.Wall", "Script", false),
            script("StarterPlayer/StarterPlayerScripts/Tests/LIVE.Wall", "LocalScript", false),
            script("ServerScriptService/Tests/LIVE.Other", "Script", true),
            script("StarterPlayer/StarterPlayerScripts/Tests/LIVE.Other", "LocalScript", true),
        ],
        "instances": [{"path": "Workspace/Probe", "class": "Part", "attributes": {}}],
    })
}

fn enabled(fake: &Fake, path: &str) -> bool {
    fake.node(path)["enabled"].as_bool().unwrap()
}

const PS: &str = "  100 01:00:00 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -protocolString roblox-studio:1+launchmode:edit+task:EditPlace+placeId:7+universeId:1 -protocolHandlerLaunch\n\
  101 00:30 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -editpid 100 -edittargetid g -placeId 7 -numTestServerPlayersUponStartup 2 -task StartServer\n\
  102 00:29 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -rbxTransportToken bG9jYWxfdGVzdA== -editpid 100 -task StartClient\n\
  200 02:00:00 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -isInstallerLaunch true -launchIntentString {\"task\":\"EditPlace\",\"placeId\":9}\n\
  201 00:40 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -editpid 200 -task StartClient\n\
  300 01:00 /Applications/RobloxStudio.app/Contents/MacOS/StudioMCP\n\
  301 01:00 /Applications/RobloxStudio.app/Contents/MacOS/RobloxCrashHandler --studioPid 100\n\
  400 05:00 /usr/bin/python3 server.py\n";

fn listed(listing: &str, pid: u32) -> bool {
    listing.lines().any(|l| l.split_whitespace().next() == Some(pid.to_string().as_str()))
}

fn proc_cmd(listing: &Path, state: Option<&Path>) -> String {
    let mut cmd = format!("/usr/bin/python3 '{}' '{}'", fixture("fake_proc.py").display(), listing.display());
    if let Some(state) = state {
        cmd.push_str(&format!(" '{}'", state.display()));
    }
    cmd
}

fn window_cmd(titles: &Path) -> String {
    format!("/usr/bin/python3 '{}' '{}'", fixture("fake_window.py").display(), titles.display())
}

/// A session fake whose Edit Studio is process 100, with its processes listed, a Git project for
/// leases and a broker.
fn session_fake() -> (Fake, Broker) {
    let fake = Fake::new(session_state());
    git::init(&fake.project());
    fake.edit(|s| s["connections"] = json!({"edit": 100}));
    fs::write(fake.listing(), PS).unwrap();
    let broker = fake.broker();
    (fake, broker)
}

#[test]
fn studio_session_start_then_end_restores_live_flags() {
    let (fake, _broker) = session_fake();
    let tag = fake.tag(100);
    let (code, out, text) = fake.run(&[
        "studio", "session", "start", "--tag", &tag, "--clients", "2", "--enable", "Wall",
        "--args", r#"{"RunId":"wall-1"}"#, "--timeout", "5", "--settle", "0",
    ]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(out["status"], "running", "{text}");
    assert_eq!(
        out["windows"],
        json!([{"studio_id": "server-1", "tag": null, "side": "Server"},
               {"studio_id": "client-1-0", "tag": null, "side": "Client", "player": "Player1"},
               {"studio_id": "client-1-1", "tag": null, "side": "Client", "player": "Player2"}])
    );
    assert!(enabled(&fake, "ServerScriptService/Tests/LIVE.Wall"));
    assert!(enabled(&fake, "StarterPlayer/StarterPlayerScripts/Tests/LIVE.Wall"));
    assert!(!enabled(&fake, "ServerScriptService/Tests/LIVE.Other"));
    assert!(!enabled(&fake, "StarterPlayer/StarterPlayerScripts/Tests/LIVE.Other"));
    assert_eq!(fake.state()["launch_args"], json!({"RunId": "wall-1", "SkipReview": true}));
    assert!(fake.project().join(".harness/sessions/edit.json").is_file());

    let (code, out, text) = fake.run(&["studio", "session", "keepalive", "--studio-id", "edit"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(out["status"], "alive", "{text}");
    let calls = fake.state()["session_calls"].clone();
    for id in ["client-1-0", "client-1-1"] {
        assert!(calls.as_array().unwrap().iter().any(|c| c == &format!("ping:Client:{id}")), "{calls}");
    }

    let (code, out, text) = fake.run(&["studio", "session", "end", "--tag", &tag]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(out["status"], "ended", "{text}");
    assert_eq!(out["restored"], 4);
    assert!(!enabled(&fake, "ServerScriptService/Tests/LIVE.Wall"));
    assert!(!enabled(&fake, "StarterPlayer/StarterPlayerScripts/Tests/LIVE.Wall"));
    assert!(enabled(&fake, "ServerScriptService/Tests/LIVE.Other"));
    assert!(enabled(&fake, "StarterPlayer/StarterPlayerScripts/Tests/LIVE.Other"));
    assert!(fake.state()["session_calls"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == "end:Server:server-1"));
    assert!(!fake.project().join(".harness/sessions/edit.json").exists());
    let (code, out, _) = fake.run(&["studio", "session", "end", "--tag", &tag]);
    assert_eq!((code, out["cause"].as_str()), (2, Some("no-session")));
}

#[test]
fn studio_session_relaunches_a_hung_start_once() {
    let (fake, _broker) = session_fake();
    fake.edit(|s| s["launch_plan"] = json!(["hang", "ok"]));
    let listing = fake.listing();
    let tag = fake.tag(100);
    let ps = proc_cmd(&listing, None);
    let kill = proc_cmd(&listing, Some(&fake.state));
    let (code, out, text) = fake.run(&[
        "studio", "session", "start", "--tag", &tag, "--clients", "2", "--enable",
        "LIVE.Wall", "--timeout", "2", "--settle", "0", "--ps-cmd", &ps, "--kill-cmd", &kill,
    ]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(out["status"], "running", "{text}");
    assert_eq!(out["attempt"], 2);
    assert_eq!(out["hung"].as_array().unwrap().len(), 1);
    assert_eq!(fake.state()["launches"], 2);
    // Only the hung place's test processes were stopped; Edit and the other place's client stay.
    let log = fs::read_to_string(listing.with_extension("txt.log")).unwrap();
    assert_eq!(log, "TERM 101\nTERM 102\n");
    let left = fs::read_to_string(&listing).unwrap();
    for pid in [100, 200, 201] {
        assert!(listed(&left, pid), "{left}");
    }
    let (code, _, text) = fake.run(&["studio", "session", "end", "--tag", &tag]);
    assert_eq!(code, 0, "{text}");
    assert!(!enabled(&fake, "ServerScriptService/Tests/LIVE.Wall"));
}

#[test]
fn studio_session_refuses_a_second_live_pair() {
    let (fake, _broker) = session_fake();
    let tag = fake.tag(100);
    let start = |enable: &[&str]| {
        let mut args = vec!["studio", "session", "start", "--tag", &tag, "--clients", "1",
                            "--timeout", "5", "--settle", "0"];
        for name in enable {
            args.extend(["--enable", name]);
        }
        fake.run(&args)
    };
    let (code, out, text) = start(&["Wall", "Other"]);
    assert_eq!(code, 2, "{text}");
    assert_eq!(out["cause"], "one-live-pair");
    assert!(fake.state()["session_calls"].is_null(), "Studio was called");

    let (code, _, text) = start(&["Wall"]);
    assert_eq!(code, 0, "{text}");
    let (code, out, text) = start(&["Other"]);
    assert_eq!(code, 2, "{text}");
    assert_eq!(out["cause"], "session-active");
    assert!(enabled(&fake, "ServerScriptService/Tests/LIVE.Wall"));
    assert!(!enabled(&fake, "ServerScriptService/Tests/LIVE.Other"));
    assert_eq!(fake.run(&["studio", "session", "end", "--tag", &tag]).0, 0);

    // A name that matches two server halves is not one pair.
    fake.edit(|s| {
        s["scripts"].as_array_mut().unwrap().push(json!({"path": "ServerScriptService/More/LIVE.Wall",
            "class": "Script", "source": "", "enabled": false}))
    });
    let (code, out, text) = start(&["Wall"]);
    assert_eq!(code, 2, "{text}");
    assert_eq!(out["cause"], "ambiguous");
}

#[test]
fn studio_session_takes_a_place_name() {
    let (fake, _broker) = session_fake();
    let start = ["studio", "session", "start", "--place", "Game", "--clients", "1", "--enable", "Wall",
                 "--timeout", "5", "--settle", "0"];
    let (code, out, text) = fake.run(&start);
    assert_eq!(code, 0, "{text}");
    assert_eq!((out["status"].as_str(), out["studio_id"].as_str()), (Some("running"), Some("edit")));
    let (code, out, text) = fake.run(&["studio", "session", "end", "--place", "Game"]);
    assert_eq!((code, out["status"].as_str()), (0, Some("ended")), "{text}");
    // A new process whose replies never show has no sure match.
    fake.edit(|s| s["connections"] = json!({}));
    fs::write(fake.listing(), PS.replace("  100 01:00:00", "  110 00:05")).unwrap();
    let calls = fake.state()["session_calls"].clone();
    let (code, out, text) = fake.run(&start);
    assert_eq!((code, out["cause"].as_str()), (2, Some("unsure-match")), "{text}");
    assert!(out["detail"].as_str().unwrap().contains("no Studio process"), "{text}");
    assert_eq!(fake.state()["session_calls"], calls, "Studio was called");
}

#[test]
fn studio_wait_times_out_as_unrun() {
    let fake = Fake::new(session_state());
    let wait = |path: &str, timeout: &str| {
        fake.run(&["studio", "wait", "--studio-id", "edit", "--path", path, "--attribute", "Done",
                   "--timeout", timeout])
    };
    let (code, out, text) = wait("Workspace/Probe", "1");
    assert_eq!(code, 2, "{text}");
    assert_eq!(out["status"], "unrun", "{text}");
    let (code, out, text) = wait("Workspace/Nothing", "0");
    assert_eq!(code, 2, "{text}");
    assert_eq!(out["status"], "missing", "{text}");
    // A run folder is gone once its results are collected, so the reply names the run.
    let (code, out, text) = wait("ServerStorage/HarnessRun_wall-1", "0");
    assert_eq!((code, &out["status"], &out["run"]), (2, &json!("missing"), &json!("wall-1")), "{text}");
    assert!(out["timeout"].is_null(), "{text}");
    fake.edit(|s| s["instances"][0]["attributes"]["Done"] = json!(true));
    let (code, out, text) = wait(r#"["Workspace","Probe"]"#, "5");
    assert_eq!(code, 0, "{text}");
    assert_eq!((out["status"].as_str(), &out["windows"][0]["value"]), (Some("done"), &json!(true)));
}

/// `harness coord` in the fake's project.
fn coord(fake: &Fake, args: &[&str]) -> (i32, Value, String) {
    let args: Vec<String> = std::iter::once("coord").chain(args.iter().copied()).map(str::to_string).collect();
    run_in(&fake.project(), &args)
}

/// The owners of the drive lease in the fake's project.
fn drivers(fake: &Fake) -> Value {
    coord(fake, &["check", "--drive"]).1["owners"].clone()
}

#[test]
fn studio_session_starts_without_a_live_pair_or_clients() {
    let (fake, _broker) = session_fake();
    fake.edit(|s| s["connections"] = json!({"edit": 100, "server-1": 101, "client-1-0": 102}));
    let tag = fake.tag(100);
    let start = |clients: &str| {
        fake.run(&["studio", "session", "start", "--tag", &tag, "--clients", clients, "--timeout", "5", "--settle", "0"])
    };
    let others = ["ServerScriptService/Tests/LIVE.Other", "StarterPlayer/StarterPlayerScripts/Tests/LIVE.Other"];
    let (code, out, text) = start("1");
    assert_eq!((code, &out["status"], &out["live"]), (0, &json!("running"), &Value::Null), "{text}");
    let row = |pid: u32, side: &str| {
        let row = fake.row(pid);
        json!({"studio_id": row["studio_id"], "tag": row["tag"], "side": side})
    };
    let mut client = row(102, "Client");
    client["player"] = json!("Player1");
    assert!(client["tag"].is_string() && client["studio_id"] == "client-1-0", "{client}");
    assert_eq!(out["windows"], json!([row(101, "Server"), client]), "{text}");
    assert!(others.iter().all(|path| !enabled(&fake, path)), "a LIVE script stayed on");
    let (code, out, text) = fake.run(&["studio", "session", "end", "--tag", &tag]);
    assert_eq!((code, &out["restored"]), (0, &json!(2)), "{text}");
    assert!(others.iter().all(|path| enabled(&fake, path)), "a LIVE script stayed off");

    // Without clients the Edit window plays the server itself.
    fs::write(fake.listing(), PS.lines().next().unwrap()).unwrap();
    fake.edit(|s| s["connections"] = json!({"edit": 100}));
    let (code, out, text) = start("0");
    assert_eq!((code, &out["status"]), (0, &json!("running")), "{text}");
    assert_eq!(out["windows"], json!([{"studio_id": "edit", "tag": tag, "side": "Server"}]), "{text}");
    let (code, out, text) = fake.run(&["studio", "session", "keepalive", "--tag", &tag]);
    assert_eq!((code, &out["status"], &out["players"]), (0, &json!("alive"), &json!(0)), "{text}");
    fake.edit(|s| s["window_attributes"] = json!({"edit": {"Workspace/Probe": {"Done": "ran"}}}));
    let (code, out, text) = fake.run(&["studio", "wait", "--tag", &tag, "--path", "Workspace/Probe", "--timeout", "5"]);
    assert_eq!((code, &out["windows"][0]["value"]), (0, &json!("ran")), "{text}");
    // The place's one window is in Play, and `--place` still finds it.
    let (code, out, text) = fake.run(&["studio", "session", "end", "--place", "Game"]);
    assert_eq!((code, &out["status"]), (0, &json!("ended")), "{text}");
    let calls = fake.state()["session_calls"].to_string();
    for call in ["ping:Server:edit", "wait:Server:edit", "end:Server:edit"] {
        assert!(calls.contains(call), "{calls}");
    }
    assert!(others.iter().all(|path| enabled(&fake, path)), "a LIVE script stayed off");
    let (code, _, text) = start("9");
    assert_ne!(code, 0, "{text}");
}

#[test]
fn studio_session_holds_the_drive_lease_until_its_end() {
    let (fake, _broker) = session_fake();
    let tag = fake.tag(100);
    let start = |extra: &[&str]| {
        fake.run_with(&["studio", "session", "start", "--tag", &tag, "--clients", "1", "--timeout", "5", "--settle", "0"], extra)
    };
    let (code, held, text) = coord(&fake, &["begin", "--owner", "other", "--drive"]);
    assert_eq!(code, 0, "{text}");
    let (code, out, text) = start(&[]);
    assert_eq!((code, &out["cause"], &out["owner"]), (2, &json!("drive-lease"), &json!("other")), "{text}");
    assert!(fake.state()["launches"].is_null(), "launched without the lease");
    assert!(enabled(&fake, "ServerScriptService/Tests/LIVE.Other"));
    assert!(!fake.project().join(".harness/sessions/edit.json").exists());

    // A numbered lease stays with its holder.
    let number = held["lease"].to_string();
    let (code, _, text) = start(&["--owner", "other", "--lease", &number]);
    assert_eq!(code, 0, "{text}");
    let (code, out, text) = fake.run(&["studio", "session", "end", "--tag", &tag]);
    assert_eq!((code, &out["drive_lease"]), (0, &json!("kept")), "{text}");
    assert_eq!(drivers(&fake), json!(["other"]));
    coord(&fake, &["end", "--owner", "other", "--lease", &number]);

    // Otherwise the session takes it, renews it and gives it back.
    assert_eq!(start(&[]).0, 0);
    assert_eq!(drivers(&fake), json!(["agent:drive"]));
    let (code, out, text) = fake.run(&["studio", "session", "keepalive", "--tag", &tag]);
    assert_eq!((code, &out["drive_lease"]), (0, &json!("held")), "{text}");
    let (code, out, text) = fake.run(&["studio", "session", "end", "--tag", &tag]);
    assert_eq!((code, &out["drive_lease"]), (0, &json!("released")), "{text}");
    assert_eq!(drivers(&fake), json!([]));

    // A start that fails gives it back too.
    fake.edit(|s| s["launch_plan"] = json!(["busy", "busy"]));
    let ps = proc_cmd(&fake.listing(), None);
    let kill = proc_cmd(&fake.listing(), Some(&fake.state));
    let (code, out, text) = start(&["--ps-cmd", &ps, "--kill-cmd", &kill]);
    assert_eq!((code, &out["status"]), (2, &json!("hung")), "{text}");
    let detail = out["detail"].as_str().unwrap();
    assert!(detail.contains("hung while saving the place") && detail.contains("restart Studio"), "{text}");
    assert_eq!(drivers(&fake), json!([]));
    assert!(enabled(&fake, "ServerScriptService/Tests/LIVE.Other"));
}

#[test]
fn studio_session_reports_the_log_of_a_lost_client() {
    let (fake, _broker) = session_fake();
    let logs = fake.dir.path().join("Logs");
    fs::create_dir(&logs).unwrap();
    let log = |id: &str| logs.join(format!("0.751.0_Studio_{id}_last.log")).display().to_string();
    let line = |text: &str| format!("2026-12-24T00:00:01.100Z,1.1,1f0,6 {text}\n");
    // Client 102 joins. Client 103 stays open without joining, and another one has closed.
    let app = "/Applications/RobloxStudio.app/Contents/MacOS";
    let mut listing = PS.replace("RobloxCrashHandler --studioPid 100", &format!(
        "RobloxCrashHandler --studioPid 100 --attachment=attachment_0.751.0_Studio_edit_last.log={} --x", log("edit")));
    listing.push_str(&format!("  103 00:29 {app}/RobloxStudio -editpid 100 -task StartClient\n"));
    listing.push_str(&format!(
        "  303 00:29 {app}/RobloxCrashHandler --studioPid 103 --attachment=attachment_0.751.0_Studio_c_last.log={} --x\n",
        log("c")));
    fs::write(fake.listing(), listing).unwrap();
    fs::write(log("old"), line("[FLog::Error] Failed to open the place long ago")).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    fake.edit(|s| {
        s["connections"] = json!({"edit": 100, "server-1": 101, "client-1-0": 102});
        s["launch_plan"] = json!(["lost", "ok"]);
        s["launch_logs"] = json!({
            log("c"): line("[FLog::Output] ready") + &line("[FLog::Error] Failed to open the place file"),
            log("gone"): line("[FLog::Network] Connection to the server timed out"),
        });
    });
    let tag = fake.tag(100);
    let ps = proc_cmd(&fake.listing(), None);
    let kill = proc_cmd(&fake.listing(), Some(&fake.state));
    let (code, out, text) = fake.run(&["studio", "session", "start", "--tag", &tag, "--clients", "2", "--timeout", "1",
                                       "--settle", "0", "--ps-cmd", &ps, "--kill-cmd", &kill]);
    assert_eq!((code, &out["status"], &out["attempt"]), (0, &json!("running"), &json!(2)), "{text}");
    let lost = &out["hung"][0]["lost_clients"];
    assert_eq!((&lost[0]["pid"], &lost[0]["log"]), (&json!(103), &json!(log("c"))), "{text}");
    assert_eq!(lost[0]["errors"], json!(["[FLog::Error] Failed to open the place file"]), "{text}");
    assert_eq!((&lost[1]["pid"], &lost[1]["log"]), (&Value::Null, &json!(log("gone"))), "{text}");
    assert_eq!(lost[1]["errors"], json!(["[FLog::Network] Connection to the server timed out"]), "{text}");
    assert_eq!(lost.as_array().unwrap().len(), 2, "{text}");
}

#[test]
fn studio_session_recovers_a_dead_test_and_turns_live_scripts_off() {
    let (fake, _broker) = session_fake();
    let tag = fake.tag(100);
    let other = "ServerScriptService/Tests/LIVE.Other";
    // The tag may stand alone. A second agent cannot start or end the test while it runs.
    let start = ["studio", "session", "start", &tag, "--clients", "1", "--timeout", "5", "--settle", "0"];
    let (code, out, text) = fake.run_with(&start, &["--enable", "Wall"]);
    assert_eq!((code, &out["left_on"][0]), (0, &json!(other)), "{text}");
    let end = ["studio", "session", "end", &tag];
    let (code, out, text) = fake.run_with(&end, &["--owner", "someone"]);
    assert_eq!((code, &out["cause"]), (2, &json!("other-owner")), "{text}");

    // The test's windows close without `end`: the next start puts its flags back first.
    fake.edit(|s| s["test_windows"] = json!([]));
    let (code, out, text) = fake.run(&start);
    assert_eq!((code, &out["recovered"]["live"]), (0, &json!("LIVE.Wall")), "{text}");
    assert!(!enabled(&fake, "ServerScriptService/Tests/LIVE.Wall"));
    let (code, out, text) = fake.run_with(&end, &["--live-off"]);
    assert_eq!((code, &out["status"], &out["turned_off"][0]), (0, &json!("ended"), &json!(other)), "{text}");
    assert!(!enabled(&fake, other));
}

#[test]
fn studio_session_relaunches_an_empty_end_and_names_a_lapsed_sign_in() {
    let (fake, _broker) = session_fake();
    let log = fake.dir.path().join("0.751.0_Studio_edit_last.log").display().to_string();
    let line = "2026-12-25T22:17:00.1Z,1.1,1f0,6,Error [FLog::TeamTestWorkflowManager] Error on checking Team Server Status: HTTP 401\n";
    let listing = PS.replace("RobloxCrashHandler --studioPid 100", &format!(
        "RobloxCrashHandler --studioPid 100 --attachment=attachment_0.751.0_Studio_edit_last.log={log} --x"));
    fs::write(fake.listing(), listing).unwrap();
    // A refusal from before the start says nothing about it.
    fs::write(&log, line).unwrap();
    fake.edit(|s| s["launch_plan"] = json!(["nil", "ok", "nil"]));
    let tag = fake.tag(100);
    let ps = proc_cmd(&fake.listing(), None);
    let kill = proc_cmd(&fake.listing(), Some(&fake.state));
    let start = || {
        fake.run(&["studio", "session", "start", "--tag", &tag, "--clients", "1", "--timeout", "5",
                   "--settle", "0", "--ps-cmd", &ps, "--kill-cmd", &kill])
    };
    let (code, out, text) = start();
    assert_eq!((code, &out["status"], &out["attempt"]), (0, &json!("running"), &json!(2)), "{text}");
    assert_eq!(fake.run(&["studio", "session", "end", "--tag", &tag]).0, 0);

    fake.edit(|s| s["launch_logs"] = json!({log.as_str(): line}));
    let (code, out, text) = start();
    assert_eq!((code, &out["status"]), (2, &json!("signed-out")), "{text}");
    assert_eq!(fake.state()["launches"], 3, "launched again without a sign-in");
}

/// An Edit Studio opened by hand, its test server and two clients whose windows share a title.
const WINDOWS_PS: &str = "  100 Wed Dec 23 13:39:54 2026     10:15:36 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio\n\
  101 Wed Dec 23 23:40:01 2026        15:30 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -editpid 100 -placeId 7 -task StartServer\n\
  102 Wed Dec 23 23:40:05 2026        15:26 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -editpid 100 -task StartClient\n\
  103 Wed Dec 23 23:40:05 2026        15:26 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -editpid 100 -task StartClient\n";
const CLIENT_TITLE: &str = "Place1 - Roblox Studio";

fn windows_fake() -> Fake {
    let mut state = session_state();
    state["test_windows"] = json!([{"id": "server", "role": "Server"}, {"id": "client-a", "role": "Client"},
                                   {"id": "client-b", "role": "Client"}]);
    state["connections"] = json!({"edit": 100, "server": 101, "client-a": 103, "client-b": 102});
    let fake = Fake::new(state);
    fs::write(fake.listing(), WINDOWS_PS).unwrap();
    fs::write(
        fake.titles(),
        format!("100\tGame - Roblox Studio\n101\t{CLIENT_TITLE}\n102\tOutput\n102\t{CLIENT_TITLE}\n103\t{CLIENT_TITLE}\n"),
    )
    .unwrap();
    fake
}

#[test]
fn studio_session_keepalive_takes_a_test_it_did_not_start() {
    let fake = windows_fake();
    git::init(&fake.project());
    let _broker = fake.broker();
    let keepalive = |name: &[&str]| fake.run_with(&["studio", "session", "keepalive"], name);
    let (edit, client) = (fake.tag(100), fake.tag(102));
    for name in [["--tag", &edit], ["--tag", &client], ["--studio-id", "server"], ["--studio-id", "edit"]] {
        fake.edit(|s| s["session_calls"] = json!([]));
        let (code, out, text) = keepalive(&name);
        assert_eq!((code, &out["status"]), (0, &json!("alive")), "{name:?}: {text}");
        assert_eq!((&out["players"], &out["windows"]), (&json!(2), &json!(3)), "{name:?}: {text}");
        let mut calls: Vec<Value> = fake.state()["session_calls"].as_array().unwrap().clone();
        calls.sort_by_key(Value::to_string);
        assert_eq!(calls, ["ping:Client:client-a", "ping:Client:client-b", "ping:Server:server"], "{name:?}");
    }
    // A window without a known Studio ID cannot be reached, and the reply says so.
    fake.edit(|s| { s["connections"].as_object_mut().unwrap().remove("client-b"); });
    fs::write(fake.listing(), WINDOWS_PS.replace("102 Wed Dec 23 23:40:05", "102 Wed Dec 23 23:59:05")).unwrap();
    let (code, out, text) = keepalive(&["--tag", &edit]);
    assert_eq!((code, &out["windows"]), (2, &json!(2)), "{text}");
    assert_eq!(out["unreachable"][0]["tag"], fake.row(102)["tag"], "{text}");

    fake.edit(|s| s["test_windows"] = json!([]));
    fs::write(fake.listing(), WINDOWS_PS.lines().next().unwrap()).unwrap();
    let (code, out, text) = keepalive(&["--tag", &edit]);
    assert_eq!((code, &out["cause"]), (2, &json!("no-test")), "{text}");
}

#[test]
fn studio_wait_watches_several_windows() {
    let fake = windows_fake();
    let _broker = fake.broker();
    let (edit, server, client) = (fake.tag(100), fake.tag(101), fake.tag(103));
    let wait = |extra: &[&str]| {
        fake.run_with(&["studio", "wait", "--path", "Workspace/Probe", "--timeout", "10"], extra)
    };
    fake.edit(|s| s["wait_plan"] = json!({
        "server": [{"Progress": "1/2"}, {"Progress": "2/2"}, {}, {"Done": true}],
        "client-a": [{"Done": false}, {"Done": "seen"}],
    }));
    let (code, out, text) = wait(&["--tag", &server, "--tag", &client, "--poke", "0"]);
    assert_eq!((code, &out["status"]), (0, &json!("done")), "{text}");
    assert_eq!(
        out["windows"],
        json!([{"studio_id": "server", "tag": server, "side": "Server", "status": "done", "value": true, "progress": "2/2"},
               {"studio_id": "client-a", "tag": client, "side": "Client", "player": null, "status": "done", "value": "seen"}])
    );
    let progress: Vec<Value> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|l| l["status"] == "progress")
        .map(|l| l["progress"].clone())
        .collect();
    assert_eq!(progress, ["1/2", "2/2"], "{text}");
    let calls = fake.state()["session_calls"].to_string();
    assert!(calls.contains("ping:Client:client-b"), "the third window was not poked: {calls}");
    assert!(calls.contains("ping:Client:client-a"), "the done window was not poked: {calls}");

    // The Edit window stands for its test: the server, or every client.
    fake.edit(|s| {
        s["session_calls"] = json!([]);
        s["window_attributes"] = json!({"client-a": {"Workspace/Probe": {"Ready": 1}},
                                        "client-b": {"Workspace/Probe": {"Broken": "no camera"}}});
    });
    let (code, out, text) = wait(&["--tag", &edit, "--side", "Client", "--attribute", "Ready",
                                   "--error-attribute", "Broken"]);
    assert_eq!((code, &out["status"], &out["error"]), (2, &json!("error"), &json!("no camera")), "{text}");
    fake.edit(|s| s["window_attributes"] = json!({"server": {"Workspace/Probe": {"Error": "boom"}}}));
    let (code, out, text) = wait(&["--tag", &edit]);
    assert_eq!((code, &out["error"], &out["windows"][0]["side"]), (2, &json!("boom"), &json!("Server")), "{text}");
    let (code, out, text) = wait(&["--studio-id", "nothing"]);
    assert_eq!((code, &out["cause"]), (3, &json!("unknown-studio")), "{text}");
}

#[test]
fn studio_session_network_sets_each_client_and_waits_for_the_ping() {
    let (fake, _broker) = session_fake();
    let tag = fake.tag(100);
    let network = |extra: &[&str]| fake.run_with(&["studio", "session", "network"], extra);
    let start = ["studio", "session", "start", "--tag", &tag, "--clients", "2", "--timeout", "5", "--settle", "0"];
    assert_eq!(fake.run(&start).0, 0);
    let (code, out, text) = network(&["--studio-id", "edit", "--delay", "100", "--jitter", "5", "--loss", "0.3"]);
    assert_eq!((code, &out["status"]), (0, &json!("settled")), "{text}");
    let rows = out["windows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{text}");
    for (row, player) in rows.iter().zip(["Player1", "Player2"]) {
        assert_eq!((&row["player"], &row["side"]), (&json!(player), &json!("Client")), "{text}");
        assert_eq!(row["inbound"], json!({"delay_ms": 100.0, "jitter_ms": 5.0, "loss_percent": 0.3}), "{text}");
        assert_eq!(row["outbound"], row["inbound"], "{text}");
        assert_eq!(row["ping_before_ms"], 20.0, "{text}");
        assert!((210.0..=230.0).contains(&row["ping_ms"].as_f64().unwrap()), "{text}");
    }
    // One client goes back; the end of the session resets the other.
    let (code, out, text) = network(&["--studio-id", "client-1-1", "--reset"]);
    assert_eq!((code, &out["status"]), (0, &json!("settled")), "{text}");
    assert_eq!(out["windows"][0]["inbound"]["delay_ms"], 0.0, "{text}");
    let (code, out, text) = network(&["--studio-id", "client-1-1", "--reset"]);
    assert_eq!((code, &out["status"]), (0, &json!("nothing-set")), "{text}");
    let (code, out, text) = network(&["--studio-id", "client-1-0"]);
    assert_eq!((code, &out["status"], &out["windows"][0]["inbound"]["delay_ms"]), (0, &json!("read"), &json!(100.0)), "{text}");
    let (code, out, text) = network(&["--studio-id", "server-1", "--delay", "1"]);
    assert_eq!((code, &out["cause"]), (2, &json!("not-client")), "{text}");
    assert_ne!(network(&["--studio-id", "edit", "--loss", "5"]).0, 0);
    // Studio delays packets by at most 500 ms each way.
    let (code, _, text) = network(&["--studio-id", "client-1-1", "--delay", "501"]);
    assert!(code != 0 && text.contains("--delay must be 0 to 500"), "{text}");
    let (code, out, text) = network(&["--studio-id", "client-1-1", "--delay", "500"]);
    assert_eq!((code, &out["windows"][0]["inbound"]["delay_ms"]), (0, &json!(500.0)), "{text}");
    fake.edit(|s| s["stuck_ping"] = json!(true));
    let (code, out, text) = network(&["--studio-id", "client-1-1", "--delay", "300", "--settle", "3"]);
    assert_eq!((code, &out["status"]), (2, &json!("unsettled")), "{text}");
    assert!(out["windows"][0]["settled_after_s"].is_null(), "{text}");

    let (code, out, text) = fake.run(&["studio", "session", "end", "--tag", &tag]);
    assert_eq!((code, out["network_reset"].as_array().map(Vec::len)), (0, Some(2)), "{text}");
    for id in ["client-1-0", "client-1-1"] {
        let now = fake.state()["network"][id]["now"].clone();
        assert!(now.as_object().unwrap().values().all(|v| v == 0), "{id}: {now}");
    }
}

#[test]
fn studio_artifact_saves_attributes_of_several_windows() {
    let fake = windows_fake();
    let rows = json!({"rows": (0..4000).map(|i| json!({"frame": i, "name": "é\n"})).collect::<Vec<_>>()}).to_string();
    fake.edit(|s| {
        s["collect_chunk"] = json!(3000);
        s["instances"][0]["attributes"] = json!({"Rows": rows, "Note": "a\r\nb", "note": "low", "Count": 12, "Ok": true, "Empty": ""});
        s["instances"].as_array_mut().unwrap().push(
            json!({"path": "Workspace/Probe/A%2FB", "class": "Folder", "attributes": {"rows": "lower"}}));
        s["window_attributes"] = json!({"client-a": {"Workspace/Probe": {"Note": "client"}}});
    });
    let artifact = |extra: &[&str]| {
        fake.run_with(&["studio", "artifact", "--path", "Workspace/Probe", "--studio-id", "server"], extra)
    };
    let read = |file: &str| fs::read_to_string(fake.project().join(".cache/P1").join(file)).unwrap();
    let (code, out, text) = artifact(&["--studio-id", "client-a", "--attribute", "Rows", "--attribute", "Note",
                                       "--attribute", "Count", "--out", ".cache/P1"]);
    assert_eq!((code, &out["status"]), (0, &json!("collected")), "{text}");
    assert_eq!((&out["windows"][1]["player"], &out["windows"][1]["values"]), (&json!("Player1"), &json!(3)), "{text}");
    assert_eq!(out["windows"][0]["files"], json!([".cache/P1/server/Workspace/Probe/Rows.json",
                                                  ".cache/P1/server/Workspace/Probe/Note.txt"]), "{text}");
    for folder in ["server", "client-Player1"] {
        assert_eq!(read(&format!("{folder}/Workspace/Probe/Rows.json")), rows);
    }
    assert_eq!(read("server/Workspace/Probe/Note.txt"), "a\r\nb");
    assert_eq!(read("client-Player1/Workspace/Probe/Note.txt"), "client");
    let index: Value = serde_json::from_str(&read("server/index.json")).unwrap();
    assert_eq!((&index[0]["bytes"], &index[2]["value"]), (&json!(rows.len()), &json!(12)), "{index}");
    let pages = fake.state()["collect_calls"].as_array().unwrap().iter().filter(|c| *c == "page:Server:server").count();
    assert!(pages > 10, "{pages} pages");
    assert_eq!(fake.state()["collect_slots"], json!({}), "a snapshot stayed in Studio");

    // Every attribute below the instance; names that differ in case alone stay apart.
    let (code, out, text) = artifact(&["--all", "--out", ".cache/P1/all"]);
    assert_eq!((code, &out["windows"][0]["values"]), (0, &json!(7)), "{text}");
    assert_eq!(read("all/server/Workspace/Probe/A%2FB/rows.txt"), "lower");
    assert_eq!(read("all/server/Workspace/Probe/Note.txt"), "a\r\nb");
    assert_eq!(read("all/server/Workspace/Probe/note~2.txt"), "low");
    assert_eq!(read("all/server/Workspace/Probe/Empty.txt"), "");

    // What is missing fails the command after the rest is saved.
    let (code, out, text) = artifact(&["--attribute", "Nope", "--attribute", "Count", "--out", ".cache/P2"]);
    assert_eq!((code, &out["windows"][0]["absent"]), (2, &json!(["Nope"])), "{text}");
    assert!(fake.project().join(".cache/P2/server/index.json").is_file());
    fake.edit(|s| s["corrupt"] = json!(true));
    let (code, out, text) = artifact(&["--attribute", "Note", "--out", ".cache/P3"]);
    assert_eq!(code, 2, "{text}");
    assert!(out["windows"][0]["cause"].as_str().unwrap().contains("studio-collect-corrupt"), "{text}");
    assert!(!fake.project().join(".cache/P3").exists());
    assert_eq!(fake.state()["collect_slots"], json!({}), "a snapshot stayed in Studio");
    let (code, out, text) = artifact(&["--attribute", "Note", "--out", "results"]);
    assert_eq!((code, &out["cause"]), (2, &json!("bad-path")), "{text}");
}

#[test]
fn studio_artifact_reads_a_driver_or_a_run_folder() {
    let fake = windows_fake();
    let text = "row\n".repeat(20_000);
    fake.edit(|s| s["artifacts"] = json!({
        "driven": {"path": "ServerScriptService/Tests/LIVE.Wall", "text": text},
        "wall-1": {"path": "ServerStorage/HarnessRun_wall-1", "text": "alone"},
    }));
    for (run, driver, expected) in [
        ("driven", r#"["ServerScriptService","Tests","LIVE.Wall"]"#, text.as_str()),
        ("wall-1", "ServerStorage.HarnessRun_wall-1", "alone"),
    ] {
        let (code, _, shown) = fake.run(&["studio", "artifact", "--studio-id", "server", "--driver", driver,
                                          "--run", run, "--out", "rows.txt"]);
        assert_eq!(code, 0, "{shown}");
        assert_eq!(fs::read_to_string(fake.project().join("rows.txt")).unwrap(), expected, "{run}");
    }
}

#[test]
fn studio_output_saves_the_console_of_each_window() {
    let fake = windows_fake();
    fake.edit(|s| s["consoles"] = json!({"edit": "edit line\n", "server": "one\ntwo\n",
                                         "client-a": "from a\n", "client-b": "from b\n"}));
    let _broker = fake.broker();
    let tag = fake.tag(100);
    let output = |extra: &[&str]| fake.run_with(&["studio", "output", "--tag", &tag], extra);
    let read = |file: &str| fs::read_to_string(fake.project().join(".cache").join(file)).unwrap();
    let (code, out, text) = output(&["--out", ".cache/run"]);
    assert_eq!((code, &out["status"]), (0, &json!("saved")), "{text}");
    assert_eq!(out["windows"][0]["file"], ".cache/run/server/console.log", "{text}");
    assert_eq!((&out["windows"][0]["lines"], &out["windows"][0]["bytes"]), (&json!(2), &json!(8)), "{text}");
    assert_eq!(read("run/server/console.log"), "one\ntwo\n");
    assert_eq!(read("run/client-Player1/console.log"), "from a\n");
    assert_eq!(read("run/client-Player2/console.log"), "from b\n");
    let (code, _, text) = output(&["--side", "Edit", "--out", ".cache/edit"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(read("edit/edit/console.log"), "edit line\n");
    let (code, out, _) = output(&["--out", "logs"]);
    assert_eq!((code, &out["cause"]), (2, &json!("bad-path")));

    // A console at its limit has dropped lines, with or without Studio's marker.
    fake.edit(|s| s["consoles"] = json!({"server": "x".repeat(20_000), "client-a": "x".repeat(19_999)}));
    let (code, out, text) = output(&["--out", ".cache/full"]);
    assert_eq!((code, &out["windows"][0]["truncated"]), (0, &json!(true)), "{text}");
    let detail = out["windows"][0]["detail"].as_str().unwrap();
    assert!(detail.contains("20000 characters") && detail.contains("--input <log>"), "{text}");
    assert!(!detail.contains("earlier runs"), "{text}");
    assert_eq!((&out["windows"][1]["truncated"], &out["windows"][1]["detail"]), (&Value::Null, &Value::Null), "{text}");

    // A test without clients runs in the Edit window, whose console outlives a run.
    fs::write(fake.listing(), WINDOWS_PS.lines().next().unwrap()).unwrap();
    fake.edit(|s| {
        s["test_windows"] = json!([]);
        s["connections"] = json!({"edit": 100});
        s["run_mode"] = json!(true);
        s["consoles"] = json!({"edit": "an earlier run\nthis run\n"});
    });
    let (code, out, text) = output(&["--out", ".cache/alone"]);
    assert_eq!((code, &out["windows"][0]["side"]), (0, &json!("Server")), "{text}");
    assert!(out["windows"][0]["detail"].as_str().unwrap().contains("lines of earlier runs"), "{text}");
    assert_eq!(out["windows"][0]["truncated"], Value::Null, "{text}");
    assert_eq!(read("alone/server/console.log"), "an earlier run\nthis run\n");
}

#[test]
fn studio_sessions_ends_the_test_of_an_edit_studio_without_arguments() {
    let fake = windows_fake();
    // No connector entry is matched, so only the command lines tell the roles.
    fake.edit(|s| s["connections"] = json!({}));
    let _broker = fake.broker();
    let edit = fake.row(100);
    assert_eq!((&edit["role"], &edit["studio_id"]), (&json!("edit"), &Value::Null), "{edit}");
    let (code, out, text) = fake.sessions(&["--end", edit["tag"].as_str().unwrap()]);
    assert_eq!((code, &out["ended"]), (0, &json!([101, 102, 103])), "{text}");
    assert!(listed(&fs::read_to_string(fake.listing()).unwrap(), 100), "Edit was stopped");
}

#[test]
fn studio_session_and_collect_programs_run_under_lute() {
    let lute = rblx_harness::gates::bundled_tool("lute");
    if !lute.is_file() {
        println!("UNRUN|the Luau programs need tools/bin/lute");
        return;
    }
    let mock = include_str!("fixtures/studio_link/lute_driver.luau");
    let mock = &mock[..mock.find("--@PROGRAM_READ").unwrap()];
    let common = include_str!("../src/studio_link/common.luau");
    let driver = format!(
        "{mock}\nlocal function sessionProgram(RequestJson)\n{common}\n{}\nend\nlocal function collectProgram(RequestJson)\n{common}\n{}\nend\n{}",
        include_str!("../src/studio_link/session.luau"),
        include_str!("../src/studio_link/collect.luau"),
        include_str!("fixtures/sec1_c/programs_driver.luau"),
    );
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("driver.luau");
    fs::write(&script, driver).unwrap();
    let out = Command::new(lute).arg("run").arg(&script).output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("PROGRAMS_OK"), "{text}");
}

/// Drops the process and windows of `pid` from the fakes.
fn close(fake: &Fake, pid: u32) {
    for file in [fake.listing(), fake.titles()] {
        let left: String = fs::read_to_string(&file)
            .unwrap()
            .lines()
            .filter(|l| l.split_whitespace().next() != Some(pid.to_string().as_str()))
            .map(|l| format!("{l}\n"))
            .collect();
        fs::write(file, left).unwrap();
    }
    fake.edit(|s| {
        let gone = s["connections"].as_object().unwrap().iter()
            .find(|(_, p)| **p == pid).map(|(id, _)| id.clone()).unwrap();
        s["connections"].as_object_mut().unwrap().remove(&gone);
        s["test_windows"].as_array_mut().unwrap().retain(|w| w["id"] != gone.as_str());
    });
}

fn living(out: &Value) -> Vec<String> {
    let mut tags: Vec<String> = out["living"].as_array().unwrap().iter()
        .map(|w| w["tag"].as_str().unwrap().to_string()).collect();
    tags.sort();
    tags
}

#[test]
fn studio_windows_with_one_title_get_their_own_tags() {
    let fake = windows_fake();
    let _broker = fake.broker();
    let (one, two) = (fake.row(102), fake.row(103));
    assert_eq!((&one["title"], &two["title"]), (&json!(CLIENT_TITLE), &json!(CLIENT_TITLE)));
    assert_eq!((&one["studio_id"], &two["studio_id"]), (&json!("client-b"), &json!("client-a")));
    let (one, two) = (one["tag"].as_str().unwrap(), two["tag"].as_str().unwrap());
    assert!(one.starts_with("client-") && two.starts_with("client-"), "{one} {two}");
    assert_ne!(one, two);
    // The Edit Studio opened by hand gets its role and place from its connector entry.
    let edit = fake.row(100);
    assert!(edit["tag"].as_str().unwrap().starts_with("edit-"), "{edit}");
    assert_eq!((&edit["role"], &edit["place"], &edit["place_id"]), (&json!("edit"), &json!("Game"), &json!(7)));
    assert_eq!(fake.row(102)["edit_tag"], edit["tag"]);

    let (code, out, text) = fake.resize(two);
    assert_eq!(code, 0, "{text}");
    assert_eq!((out["status"].as_str(), out["size"].as_str()), (Some("resized"), Some("1280x720")));
    assert_eq!(fake.resizes(), format!("resize 103 1 {CLIENT_TITLE} 1280x720\n"));
    assert_eq!(fake.resize(one).0, 0);
    assert!(fake.resizes().ends_with(&format!("resize 102 2 {CLIENT_TITLE} 1280x720\n")), "{}", fake.resizes());
}

#[test]
fn studio_window_refuses_the_tag_of_a_closed_window() {
    let fake = windows_fake();
    let _broker = fake.broker();
    let tag = fake.tag(102);
    close(&fake, 102);
    let (code, out, text) = fake.resize(&tag);
    assert_eq!(code, 2, "{text}");
    assert_eq!((out["status"].as_str(), out["cause"].as_str()), (Some("refused"), Some("ended-tag")), "{text}");
    let mut left = vec![fake.tag(100), fake.tag(101), fake.tag(103)];
    left.sort();
    assert_eq!(living(&out), left);
    let (code, out, _) = fake.sessions(&["--end", &tag]);
    assert_eq!((code, out["cause"].as_str()), (2, Some("ended-tag")));
    let (code, out, _) = fake.run(&["studio", "session", "end", "--tag", &tag]);
    assert_eq!((code, out["cause"].as_str()), (2, Some("ended-tag")));
    assert_eq!(fake.resizes(), "", "a window moved");
    assert!(!fake.listing().with_extension("txt.log").exists(), "a process was signalled");
}

#[test]
fn studio_window_tags_never_pass_to_a_reused_pid() {
    let fake = windows_fake();
    let _broker = fake.broker();
    let old = fake.tag(102);
    close(&fake, 102);
    // Nothing lists the windows between the exit and the new process.
    fake.edit(|s| {
        s["test_windows"].as_array_mut().unwrap().push(json!({"id": "client-c", "role": "Client"}));
        s["connections"]["client-c"] = json!(102);
    });
    let mut listing = fs::read_to_string(fake.listing()).unwrap();
    listing.push_str("  102 Wed Dec 23 23:58:41 2026        00:02 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio -editpid 100 -task StartClient\n");
    fs::write(fake.listing(), listing).unwrap();
    let mut titles = fs::read_to_string(fake.titles()).unwrap();
    titles.push_str(&format!("102\t{CLIENT_TITLE}\n"));
    fs::write(fake.titles(), titles).unwrap();
    let new = fake.tag(102);
    assert_ne!(old, new);
    let (code, out, text) = fake.resize(&old);
    assert_eq!((code, out["cause"].as_str()), (2, Some("ended-tag")), "{text}");
    assert!(living(&out).contains(&new) && !living(&out).contains(&old), "{text}");
    assert_eq!(fake.resizes(), "");
    assert_eq!(fake.resize(&new).0, 0);
    assert_eq!(fake.resizes(), format!("resize 102 1 {CLIENT_TITLE} 1280x720\n"));
}

#[test]
fn studio_window_tags_survive_title_changes() {
    let fake = windows_fake();
    let broker = fake.broker();
    let tags = || [100, 101, 102, 103].map(|pid| fake.tag(pid));
    let before = tags();
    fs::write(
        fake.titles(),
        "100\tLobby - Roblox Studio\n101\tServer - Roblox Studio\n102\tA - Roblox Studio\n103\tB - Roblox Studio\n",
    )
    .unwrap();
    assert_eq!(fake.row(102)["title"], "A - Roblox Studio");
    assert_eq!(tags(), before);
    // A new broker makes new tags and knows none of the old ones.
    drop(broker);
    let _broker = fake.broker();
    let after = tags();
    assert!(before.iter().all(|t| !after.contains(t)), "{before:?} {after:?}");
    let (code, out, text) = fake.resize(&before[2]);
    assert_eq!((code, out["cause"].as_str()), (2, Some("unknown-tag")), "{text}");
    assert_eq!(living(&out).len(), 4);
    assert_eq!(fake.resizes(), "");
}

#[test]
fn studio_window_tags_stay_in_memory() {
    let (fake, broker) = session_fake();
    fs::write(fake.titles(), "100\tGame - Roblox Studio\n").unwrap();
    let tags: Vec<String> = [100, 101, 102, 200, 201].map(|pid| fake.tag(pid)).to_vec();
    let (code, _, text) = fake.resize(&tags[0]);
    assert_eq!(code, 0, "{text}");
    let (code, _, text) = fake.run(&["studio", "session", "start", "--tag", &tags[0], "--clients", "1",
                                     "--enable", "Wall", "--timeout", "5", "--settle", "0"]);
    assert_eq!(code, 0, "{text}");
    assert!(fake.project().join(".harness/sessions/edit.json").is_file());
    // The home holds the project, the temporary folder, the cache and the fakes' files.
    let search = || {
        let mut read = 0;
        for entry in walkdir::WalkDir::new(fake.dir.path()) {
            let entry = entry.unwrap();
            let name = entry.path().display().to_string();
            assert!(tags.iter().all(|t| !name.contains(t)), "{name}");
            if entry.file_type().is_file() {
                read += 1;
                let bytes = fs::read(entry.path()).unwrap();
                let text = String::from_utf8_lossy(&bytes);
                assert!(tags.iter().all(|t| !text.contains(t)), "a tag is in {name}");
            }
        }
        assert!(read > 5, "only {read} files were searched");
    };
    search();
    assert_eq!(fake.run(&["studio", "session", "end", "--tag", &tags[0]]).0, 0);
    drop(broker);
    search();
}

#[test]
fn studio_windows_leave_an_unsure_match_empty() {
    let fake = windows_fake();
    // No process carries client-a's replies, and client-b's leave the Edit process.
    fake.edit(|s| s["connections"] = json!({"edit": 100, "server": 101, "client-b": 100}));
    let _broker = fake.broker();
    let (code, out, text) = fake.sessions(&[]);
    assert_eq!(code, 0, "{text}");
    for row in out["processes"].as_array().unwrap() {
        let client = row["role"] == "client";
        assert_eq!(row["studio_id"].is_null(), client, "{text}");
        assert_eq!(row["why"].is_string(), client, "{text}");
    }
    let why = |id: &str| {
        let rows = out["untied"].as_array().unwrap();
        let row = rows.iter().find(|u| u["studio_id"] == id).unwrap_or_else(|| panic!("{text}"));
        row["why"].as_str().unwrap().to_string()
    };
    assert!(why("client-a").contains("no Studio process"), "{text}");
    assert!(why("client-b").contains("edit-"), "{text}");
    // An untied window still has a tag that reaches it, but no session can start from it.
    let tag = fake.tag(103);
    assert_eq!(fake.resize(&tag).0, 0);
    let start = |tag: &str| {
        fake.run(&["studio", "session", "start", "--tag", tag, "--clients", "1", "--enable", "Wall"])
    };
    let (code, out, text) = start(&tag);
    assert_eq!((code, out["cause"].as_str()), (2, Some("not-edit")), "{text}");
    fake.edit(|s| s["connections"] = json!({}));
    fs::write(fake.listing(), WINDOWS_PS.replace("13:39:54", "13:39:55")).unwrap();
    let (code, out, text) = start(&fake.tag(100));
    assert_eq!((code, out["cause"].as_str()), (2, Some("unsure-match")), "{text}");
    assert!(fake.state()["session_calls"].is_null(), "Studio was called");
}

#[test]
fn studio_window_refuses_an_unknown_tag_and_an_unclear_window() {
    let (fake, _broker) = session_fake();
    let titles = fake.titles();
    fs::write(&titles, "102\tPlace1 - Roblox Studio\n102\tOutput\n101\tOutput\n200\tA - Roblox Studio\n200\tB - Roblox Studio\n").unwrap();
    let (code, out, text) = fake.resize("client-0000");
    assert_eq!(code, 2, "{text}");
    assert_eq!(out["cause"], "unknown-tag", "{text}");
    assert_eq!(living(&out).len(), 5);
    let (code, out, _) = fake.resize(&fake.tag(101));
    assert_eq!((code, out["cause"].as_str()), (2, Some("no-window")));
    assert_eq!(out["titles"], json!(["Output"]));
    let (code, out, _) = fake.resize(&fake.tag(200));
    assert_eq!((code, out["cause"].as_str()), (2, Some("ambiguous-window")));
    assert!(!titles.with_extension("txt.log").exists(), "resized after a refusal");

    let (code, out, text) = fake.resize(&fake.tag(102));
    assert_eq!(code, 0, "{text}");
    assert_eq!((out["status"].as_str(), out["size"].as_str()), (Some("resized"), Some("1280x720")));
    let log = fs::read_to_string(titles.with_extension("txt.log")).unwrap();
    assert_eq!(log, "resize 102 1 Place1 - Roblox Studio 1280x720\n");
}

#[test]
fn studio_sessions_parses_ps_output_and_ends_only_test_processes() {
    let (fake, _broker) = session_fake();
    let listing = fake.listing();
    fs::write(fake.titles(), "").unwrap();
    let sessions = |extra: &[&str]| fake.sessions(extra);
    let (code, out, text) = sessions(&[]);
    assert_eq!(code, 0, "{text}");
    let rows: Vec<(u64, String, Value)> = out["processes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["pid"].as_u64().unwrap(), p["role"].as_str().unwrap().to_string(), p["editpid"].clone()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (100, "edit".into(), Value::Null),
            (101, "server".into(), json!(100)),
            (102, "client".into(), json!(100)),
            (200, "edit".into(), Value::Null),
            (201, "client".into(), json!(200)),
        ]
    );
    assert_eq!(out["processes"][0]["place_id"], 7);
    assert_eq!(out["processes"][3]["place_id"], 9);

    let (code, out, text) = sessions(&["--end", &fake.tag(101)]);
    assert_eq!(code, 2, "{text}");
    assert!(out["detail"].as_str().unwrap().starts_with("not-edit"), "{text}");
    assert!(!listing.with_extension("txt.log").exists());

    let (code, out, text) = sessions(&["--end", &fake.tag(100)]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(out["ended"], json!([101, 102]));
    assert_eq!(fs::read_to_string(listing.with_extension("txt.log")).unwrap(), "TERM 101\nTERM 102\n");
    let left = fs::read_to_string(&listing).unwrap();
    assert!(listed(&left, 100) && listed(&left, 201) && !listed(&left, 101), "{left}");
}

fn shop_state() -> Value {
    json!({
        "place_id": 7,
        "scripts": [
            {"path": "ServerScriptService/Services/Shop", "class": "ModuleScript", "source": "return 1\n"},
            {"path": "ServerScriptService/Services/Shop/Util", "class": "ModuleScript", "source": "return 2\n"},
        ],
        "instances": [],
    })
}

#[test]
fn studio_backup_marks_its_root_harnessbackup() {
    let fake = Fake::new(shop_state());
    let backup = |label: &str| {
        fake.run(&["studio", "backup", "ServerScriptService/Services/Shop", "--label", label,
                   "--studio-id", "fake"])
    };
    let (code, out, text) = backup("before-sale");
    assert_eq!(code, 0, "{text}");
    assert_eq!(out["path"], "ServerStorage/HarnessBackups/before-sale");
    let root = fake.node("ServerStorage/HarnessBackups/before-sale");
    assert_eq!(root["attributes"]["HarnessBackup"], true);
    let copy = fake.node("ServerStorage/HarnessBackups/before-sale/Shop");
    assert_eq!(copy["attributes"]["HarnessSource"], "ServerScriptService/Services/Shop");
    assert_eq!(copy["source"], "return 1\n");
    assert_eq!(fake.node("ServerStorage/HarnessBackups/before-sale/Shop/Util")["source"], "return 2\n");
    let (code, out, _) = backup("before-sale");
    assert_eq!((code, out["cause"].as_str()), (2, Some("label-exists")));
    let (code, _, text) = backup("../x");
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("--label"), "{text}");
}

#[test]
fn studio_checkpoint_saves_compares_and_restores_in_place_copies() {
    let fake = Fake::new(shop_state());
    let checkpoint = |action: &str, extra: &[&str]| {
        let mut args = vec!["studio", "checkpoint", action, "--label", "cp1", "--studio-id", "fake"];
        args.extend_from_slice(extra);
        fake.run(&args)
    };
    let (code, _, text) = checkpoint("restore", &[]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("checkpoint-missing"), "{text}");
    let (code, out, text) = checkpoint("save", &["--path", "ServerScriptService/Services/Shop"]);
    assert_eq!((code, out["status"].as_str()), (0, Some("saved")), "{text}");
    let (code, out, text) = checkpoint("compare", &[]);
    assert_eq!((code, out["status"].as_str()), (0, Some("same")), "{text}");
    assert_eq!(out["same"], 2);

    fake.edit(|s| {
        let scripts = s["scripts"].as_array_mut().unwrap();
        scripts.retain(|x| x["path"] != "ServerScriptService/Services/Shop/Util");
        for x in scripts.iter_mut() {
            if x["path"] == "ServerScriptService/Services/Shop" {
                x["source"] = json!("return 3\n");
            }
        }
        scripts.push(json!({"path": "ServerScriptService/Services/Shop/New", "class": "ModuleScript",
                            "source": "return 4\n"}));
    });
    let (code, out, text) = checkpoint("compare", &[]);
    assert_eq!((code, out["status"].as_str()), (0, Some("differs")), "{text}");
    assert_eq!(out["changed"], json!(["ServerScriptService/Services/Shop"]));
    assert_eq!(out["missing"], json!(["ServerScriptService/Services/Shop/Util"]));
    assert_eq!(out["added"], json!(["ServerScriptService/Services/Shop/New"]));
    assert!(!text.contains("return 3") && !text.contains("return 1"), "source echoed: {text}");

    let before = fake.state()["commits"].as_u64().unwrap_or(0);
    let (code, out, text) = checkpoint("restore", &[]);
    assert_eq!((code, out["status"].as_str()), (0, Some("restored")), "{text}");
    assert_eq!((out["written"].as_u64(), out["created"].as_u64()), (Some(1), Some(1)));
    assert_eq!(fake.state()["commits"].as_u64().unwrap(), before + 1, "one batch");
    assert_eq!(fake.node("ServerScriptService/Services/Shop")["source"], "return 1\n");
    assert_eq!(fake.node("ServerScriptService/Services/Shop/Util")["source"], "return 2\n");
    assert_eq!(fake.node("ServerScriptService/Services/Shop/New")["source"], "return 4\n");
    let (_, out, _) = checkpoint("compare", &[]);
    assert_eq!((out["same"].as_u64(), out["added"].as_array().unwrap().len()), (Some(2), 1));
    let entries: Vec<String> = fs::read_dir(fake.project()).unwrap().flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(entries.is_empty(), "files written: {entries:?}");
}

fn model(name: &str, with_script: bool) -> Vec<u8> {
    let mut seed: u64 = 7;
    let noise: String = (0..150_000)
        .map(|_| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            char::from(b'a' + ((seed >> 33) % 26) as u8)
        })
        .collect();
    let mut root = InstanceBuilder::new("Model")
        .with_name(name)
        .with_child(InstanceBuilder::new("Part").with_name("Base"))
        .with_child(InstanceBuilder::new("StringValue").with_name("Noise").with_property("Value", Variant::String(noise)));
    if with_script {
        root = root.with_child(InstanceBuilder::new("Folder").with_name("Logic")
            .with_child(InstanceBuilder::new("Script").with_name("Run")));
    }
    let dom = WeakDom::new(InstanceBuilder::new("DataModel").with_child(root));
    let mut bytes = Vec::new();
    rbx_binary::to_writer(&mut bytes, &dom, dom.root().children()).unwrap();
    bytes
}

#[test]
fn studio_models_push_and_pull_refuse_scripts() {
    let fake = Fake::new(json!({"place_id": 7, "scripts": [
        {"path": "Workspace/Scripted/Run", "class": "Script", "source": "print(1)\n"}],
        "instances": []}));
    let models = fake.project().join(".harness/models");
    fs::create_dir_all(&models).unwrap();
    let crate_bytes = model("Crate", false);
    assert!(crate_bytes.len() > 72_000, "the model spans several pages");
    fs::write(models.join("Crate.rbxm"), &crate_bytes).unwrap();
    fs::write(models.join("Rigged.rbxm"), model("Rigged", true)).unwrap();

    let (code, out, text) = fake.run(&["studio", "models", "push", ".harness/models/Rigged.rbxm",
        "--parent", "Workspace", "--studio-id", "fake"]);
    assert_eq!(code, 2, "{text}");
    assert_eq!((out["cause"].as_str(), out["first"].as_str()), (Some("holds-scripts"), Some("Rigged/Logic/Run")));
    assert!(fake.state()["calls"].is_null(), "Studio was called");

    let (code, out, text) = fake.run(&["studio", "models", "push", ".harness/models/Crate.rbxm",
        "--parent", "Workspace", "--studio-id", "fake"]);
    assert_eq!((code, out["status"].as_str()), (0, Some("pushed")), "{text}");
    assert_eq!(fake.state()["pushes"], json!(["Workspace/Crate"]));

    fake.edit(|s| s["models"] = json!({"Workspace/Crate":
        base64::engine::general_purpose::STANDARD.encode(&crate_bytes)}));
    let (code, out, text) = fake.run(&["studio", "models", "pull", "Workspace/Crate", "--out",
        ".harness/models/Pulled.rbxm", "--studio-id", "fake"]);
    assert_eq!((code, out["status"].as_str()), (0, Some("pulled")), "{text}");
    assert_eq!(fs::read(models.join("Pulled.rbxm")).unwrap(), crate_bytes);
    assert!(fake.state()["tree_slots"].as_object().unwrap().is_empty(), "slot left in Studio");

    let (code, out, text) = fake.run(&["studio", "models", "pull", "Workspace/Scripted", "--out",
        ".harness/models/Scripted.rbxm", "--studio-id", "fake"]);
    assert_eq!((code, out["cause"].as_str()), (2, Some("holds-scripts")), "{text}");
    assert!(!models.join("Scripted.rbxm").exists());
    let (code, _, text) = fake.run(&["studio", "models", "pull", "Workspace/Crate", "--out",
        "models/Crate.rbxm", "--studio-id", "fake"]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("dot folder"), "{text}");
}

#[test]
fn studio_attributes_remove_only_unread_names_through_the_batch_writer() {
    let fake = Fake::new(json!({
        "place_id": 7,
        "scripts": [{"path": "ServerScriptService/Reader", "class": "Script",
                     "source": "local tier = workspace.Map:GetAttribute(\"Tier\")\n"}],
        "instances": [
            {"path": "Workspace/Map", "class": "Folder",
             "attributes": {"Tier": 1, "Debug": 2, "HarnessManaged": true}},
            {"path": "Workspace/Map/Piece", "class": "Part", "attributes": {"WorstPiece": 3, "Tier": 2}},
        ],
    }));
    let attributes = |extra: &[&str]| {
        let mut args = vec!["studio", "attributes"];
        args.extend_from_slice(extra);
        args.extend(["--studio-id", "fake"]);
        fake.run(&args)
    };
    let (code, out, text) = attributes(&["audit", "--path", "Workspace/Map"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(out["unread"], json!(["Debug", "WorstPiece"]), "{text}");
    assert!(!text.contains("GetAttribute(\"Tier\")"), "source echoed");
    let (code, out, _) = attributes(&["audit", "--path", "Workspace/Gone"]);
    assert_eq!((code, out["status"].as_str()), (2, Some("missing")));
    let (code, _, text) = attributes(&["remove", "--path", "Workspace/Map"]);
    assert_eq!(code, 2, "{text}");

    let (code, out, text) = attributes(&["remove", "--unread", "--keep", "Debug", "--path", "Workspace/Map"]);
    assert_eq!((code, out["status"].as_str()), (0, Some("removed")), "{text}");
    assert_eq!(out["names"], json!(["WorstPiece"]));
    assert_eq!(fake.node("Workspace/Map/Piece")["attributes"], json!({"Tier": 2}));
    assert_eq!(fake.node("Workspace/Map")["attributes"], json!({"Tier": 1, "Debug": 2, "HarnessManaged": true}));
    assert_eq!(fake.state()["removals"], json!([{"path": "Workspace/Map", "names": ["WorstPiece"]}]));

    fake.edit(|s| s["scripts"].as_array_mut().unwrap().push(json!({"path": "ServerScriptService/Copier",
        "class": "Script", "source": "for k in x:GetAttributes() do end\n"})));
    let (code, out, _) = attributes(&["remove", "--unread", "--path", "Workspace/Map"]);
    assert_eq!((code, out["cause"].as_str()), (2, Some("dynamic-readers")));
    assert_eq!(fake.node("Workspace/Map")["attributes"]["Debug"], 2);
    let (code, _, text) = attributes(&["remove", "--unread", "--allow-dynamic", "--path", "Workspace/Map"]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(fake.node("Workspace/Map")["attributes"], json!({"Tier": 1, "HarnessManaged": true}));
}

#[test]
fn place_names_resolve_the_studio_id() {
    let fake = Fake::new(json!({
        "place_id": 7,
        "studios": [{"id": "edit-7", "name": "Game", "mode": "Edit", "placeId": 7, "persistedToCloud": true},
                    {"id": "edit-9", "name": "Lobby", "mode": "Edit", "placeId": 9, "persistedToCloud": true}],
        "scripts": [], "instances": [{"path": "Workspace/Probe", "class": "Part", "attributes": {"Done": 1}}],
    }));
    fs::write(fake.project().join("AGENTS.md"), "# Game\n\n## places\n\nGame|7\nLobby|9\n").unwrap();
    let wait = |place: &str| {
        fake.run(&["studio", "wait", "--place", place, "--path", "Workspace/Probe", "--attribute",
                   "Done", "--timeout", "1", "--side", "Edit"])
    };
    let (code, out, text) = wait("Game");
    assert_eq!((code, out["status"].as_str()), (0, Some("done")), "{text}");
    assert!(fake.state()["session_calls"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c.as_str().unwrap().ends_with(":Edit:edit-7")));
    let (code, _, text) = wait("Arena");
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("unknown-place"), "{text}");
    fake.edit(|s| s["studios"][1]["placeId"] = json!(7));
    let (code, _, text) = wait("Game");
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("ambiguous-studio"), "{text}");
}
