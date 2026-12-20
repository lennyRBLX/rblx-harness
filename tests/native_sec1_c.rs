//! Test sessions, Studio processes and windows, backups and checkpoints, models, attribute
//! removal and `--place`, against the fake StudioMCP in tests/fixtures/sec1_c.
use base64::Engine;
use rbx_dom_weak::{types::Variant, InstanceBuilder, WeakDom};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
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
}

fn run_in(dir: &Path, args: &[String]) -> (i32, Value, String) {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_harness"))
        .args(args)
        .current_dir(dir)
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

#[test]
fn studio_session_start_then_end_restores_live_flags() {
    let fake = Fake::new(session_state());
    let (code, out, text) = fake.run(&[
        "studio", "session", "start", "--studio-id", "edit", "--clients", "2", "--enable", "Wall",
        "--args", r#"{"RunId":"wall-1"}"#, "--timeout", "5", "--settle", "0",
    ]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(out["status"], "running", "{text}");
    assert_eq!(out["server"], "server-1");
    assert_eq!(out["clients"].as_array().unwrap().len(), 2);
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

    let (code, out, text) = fake.run(&["studio", "session", "end", "--studio-id", "edit"]);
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
    let (code, out, _) = fake.run(&["studio", "session", "end", "--studio-id", "edit"]);
    assert_eq!((code, out["cause"].as_str()), (2, Some("no-session")));
}

#[test]
fn studio_session_relaunches_a_hung_start_once() {
    let fake = Fake::new(session_state());
    fake.edit(|s| s["launch_plan"] = json!(["hang", "ok"]));
    let listing = fake.dir.path().join("ps.txt");
    fs::write(&listing, PS).unwrap();
    let ps = proc_cmd(&listing, None);
    let kill = proc_cmd(&listing, Some(&fake.state));
    let (code, out, text) = fake.run(&[
        "studio", "session", "start", "--studio-id", "edit", "--clients", "2", "--enable",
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
    let (code, _, text) = fake.run(&["studio", "session", "end", "--studio-id", "edit"]);
    assert_eq!(code, 0, "{text}");
    assert!(!enabled(&fake, "ServerScriptService/Tests/LIVE.Wall"));
}

#[test]
fn studio_session_refuses_a_second_live_pair() {
    let fake = Fake::new(session_state());
    let start = |enable: &[&str]| {
        let mut args = vec!["studio", "session", "start", "--studio-id", "edit", "--clients", "1",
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
    assert_eq!(fake.run(&["studio", "session", "end", "--studio-id", "edit"]).0, 0);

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
    fake.edit(|s| s["instances"][0]["attributes"]["Done"] = json!(true));
    let (code, out, text) = wait(r#"["Workspace","Probe"]"#, "5");
    assert_eq!(code, 0, "{text}");
    assert_eq!((out["status"].as_str(), &out["value"]), (Some("done"), &json!(true)));
}

#[test]
fn studio_window_refuses_a_title_mismatch() {
    let fake = Fake::new(session_state());
    let listing = fake.dir.path().join("ps.txt");
    fs::write(&listing, PS).unwrap();
    let titles = fake.dir.path().join("titles.txt");
    fs::write(&titles, "102\tPlace1 - Roblox Studio\n102\tOutput\n101\tServer - Roblox Studio\n").unwrap();
    let window_cmd = format!("/usr/bin/python3 '{}' '{}'", fixture("fake_window.py").display(), titles.display());
    let ps = proc_cmd(&listing, None);
    let window = |pid: &str, title: &str| {
        run_in(&fake.project(), &["studio", "window", "--pid", pid, "--expect-title", title,
            "--size", "1280x720", "--ps-cmd", &ps, "--window-cmd", &window_cmd]
            .map(str::to_string))
    };
    let (code, out, text) = window("102", "Server - Roblox Studio");
    assert_eq!(code, 2, "{text}");
    assert_eq!(out["cause"], "title-mismatch", "{text}");
    assert_eq!(out["titles"], json!(["Place1 - Roblox Studio", "Output"]));
    assert!(!titles.with_extension("txt.log").exists(), "resized after a mismatch");
    let (code, out, _) = window("400", "Place1 - Roblox Studio");
    assert_eq!((code, out["cause"].as_str()), (2, Some("not-studio")));

    let (code, out, text) = window("102", "Place1 - Roblox Studio");
    assert_eq!(code, 0, "{text}");
    assert_eq!((out["status"].as_str(), out["size"].as_str()), (Some("resized"), Some("1280x720")));
    let log = fs::read_to_string(titles.with_extension("txt.log")).unwrap();
    assert_eq!(log, "resize 102 1 Place1 - Roblox Studio 1280x720\n");
}

#[test]
fn studio_sessions_parses_ps_output_and_ends_only_test_processes() {
    let dir = tempfile::tempdir().unwrap();
    let listing = dir.path().join("ps.txt");
    fs::write(&listing, PS).unwrap();
    let cmd = proc_cmd(&listing, None);
    let sessions = |extra: &[&str]| {
        let mut args = vec!["studio", "sessions", "--ps-cmd", &cmd, "--kill-cmd", &cmd];
        args.extend_from_slice(extra);
        run_in(dir.path(), &args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    };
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

    let (code, out, text) = sessions(&["--end", "101"]);
    assert_eq!(code, 2, "{text}");
    assert!(out["detail"].as_str().unwrap().starts_with("not-edit"), "{text}");
    assert!(!listing.with_extension("txt.log").exists());

    let (code, out, text) = sessions(&["--end", "100"]);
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
