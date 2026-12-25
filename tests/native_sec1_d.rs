//! Persist checks and the LIVE scaffold, Runner freshness, pair diffs, Git package pushes,
//! collector hints, profile JSON errors, and the PeerTiming and RemoteCensus test support.
#[path = "support/mcp.rs"]
mod mcp;

use rblx_harness::buffer::{encode_records, Collector};
use rblx_harness::source_digest::digest;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");
const PLACE_ID: u64 = 1001;

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn lute() -> Option<PathBuf> {
    let lute = rblx_harness::gates::bundled_tool("lute");
    if lute.is_file() {
        Some(lute)
    } else {
        println!("UNRUN|requires tools/bin/lute");
        None
    }
}

fn lute_run(lute: &Path, script: &Path) -> String {
    let out = Command::new(lute).arg("run").arg(script).output().unwrap();
    assert!(out.status.success(), "{}", text(&out));
    text(&out)
}

/// A guards fake Studio over a state file, a project folder and a HOME whose API globals stub
/// keeps the rule checks offline.
struct Place {
    dir: tempfile::TempDir,
    state: PathBuf,
}

impl Place {
    fn new(scripts: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("studio.json");
        fs::write(
            &state,
            json!({"place_id": PLACE_ID, "scripts": scripts, "instances": []}).to_string(),
        )
        .unwrap();
        let cache = dir.path().join("home/.cache/harness");
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            cache.join("api_globals.luau"),
            r#"return { services = { "Players", "ReplicatedStorage", "RunService", "ServerScriptService", "ServerStorage", "Workspace" } }"#,
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("project")).unwrap();
        Self { dir, state }
    }

    fn project(&self) -> PathBuf {
        self.dir.path().join("project")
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

    fn source(&self, path: &str) -> String {
        self.state()["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["path"] == path)
            .unwrap_or_else(|| panic!("no script at {path}"))["source"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Runs the harness in `root` against this Studio, feeding `stdin`.
    fn harness(&self, root: &Path, args: &[&str], stdin: Option<&str>) -> Output {
        let mut child = Command::new(BIN)
            .arg("--root")
            .arg(root)
            .args(args)
            .args(["--studio-id", "fake", "--mcp-cmd", &self.cmd()])
            .env("HOME", self.dir.path().join("home"))
            .env("RBLX_HARNESS_TESTING", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(stdin.unwrap_or("").as_bytes()).unwrap();
        drop(input);
        child.wait_with_output().unwrap()
    }

    /// `check studio` on `paths` from a project that maps no place, so the rules read Studio
    /// directly.
    fn check(&self, paths: &[&str]) -> Value {
        let mut args = vec!["check", "studio", "--json"];
        for path in paths {
            args.extend(["--path", path]);
        }
        let out = self.harness(&self.project(), &args, None);
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", text(&out)))
    }
}

fn blocking_rules(report: &Value) -> Vec<Value> {
    report["rules"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|family| family["status"] != 0)
        .cloned()
        .collect()
}

#[test]
fn persist_on_a_dotted_name_script_returns_the_hook_checks() {
    if lute().is_none() {
        return;
    }
    let path = "ServerScriptService/Tests/LIVE.Probe";
    let source = "const RunService = game:GetService(\"RunService\")\n\nprint(RunService:IsStudio())\n";
    let place = Place::new(json!([{"path": path, "class": "Script", "source": source}]));
    let pairs = json!([{"find": "IsStudio())", "replace": "IsStudio(), tick())"}]).to_string();
    let out = place.harness(
        &place.project(),
        &[
            "studio",
            "source",
            "persist",
            "--path",
            r#"["ServerScriptService","Tests","LIVE.Probe"]"#,
            "--expected-digest",
            &digest(source.as_bytes()),
            "--pairs",
            "-",
        ],
        Some(&pairs),
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    assert_eq!(reply["path"], path);
    assert!(place.source(path).contains("tick()"));
    // The written script gets the multi_edit hook's checks: tick() is a correctness finding.
    // This project maps no place, so the language-server half is `unrun`; the rules still run.
    let checks = &reply["checks"];
    assert!(
        matches!(checks["status"].as_str(), Some("blocked" | "unrun")),
        "{reply}"
    );
    let summary: Vec<&str> = checks["summary"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        summary
            .iter()
            .any(|line| line.starts_with(&format!("{path}:3:")) && line.contains("BC8")),
        "{reply}"
    );
    assert!(!text(&out).contains("print(RunService"), "source echoed");
}

#[test]
fn scaffolded_live_pair_passes_check_studio() {
    if lute().is_none() {
        return;
    }
    let place = Place::new(json!([]));
    let game = place.dir.path().join("game");
    fs::create_dir_all(&game).unwrap();
    fs::write(
        game.join("AGENTS.md"),
        format!("# Game\n\n## places\n\nLobby|{PLACE_ID}\n"),
    )
    .unwrap();
    let out = place.harness(
        &game,
        &["scaffold", "module", "--test", "LIVE.Probe", "--place", "Lobby"],
        None,
    );
    let log = text(&out);
    assert_eq!(out.status.code(), Some(0), "{log}");
    let server = "ServerScriptService/Tests/LIVE.Probe";
    let client = "StarterPlayer/StarterPlayerScripts/Tests/LIVE.Probe";
    let state = place.state();
    let class = |path: &str| {
        state["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["path"] == path)
            .map(|s| s["class"].clone())
    };
    assert_eq!(class(server), Some(json!("Script")), "{log}");
    assert_eq!(class(client), Some(json!("LocalScript")), "{log}");
    // Each half's digest is printed for `studio source persist`.
    for path in [server, client] {
        let line = format!("|digest={}", digest(place.source(path).as_bytes()));
        assert!(
            log.lines()
                .any(|l| l.starts_with(&format!("{path}|")) && l.ends_with(&line)),
            "{log}"
        );
        assert!(place.source(path).contains("Runner.RunAsync(script"));
    }
    assert!(log.contains(&format!("{server}|Script|place=Lobby|TestSupport=pushed")));
    assert!(log.contains(&format!("{client}|LocalScript|place=Lobby|TestSupport=pushed")));
    assert_eq!(state["pushes"].as_array().unwrap().len(), 2);

    // Both halves pass the correctness, replication, style and performance rules.
    let report = place.check(&[server, client]);
    assert_eq!(report["missing"], json!([]), "{report}");
    assert_eq!(report["rules"].as_array().unwrap().len(), 4, "{report}");
    for family in report["rules"].as_array().unwrap() {
        assert_eq!(family["status"], 0, "{report}");
        assert_eq!(family["findings"], json!([]), "{report}");
    }

    // A second LIVE scaffold of the same name is refused, and LIVE takes no side.
    let again = place.harness(
        &game,
        &["scaffold", "module", "--test", "LIVE.Probe", "--place", "Lobby"],
        None,
    );
    assert_eq!(again.status.code(), Some(2), "{}", text(&again));
    assert!(text(&again).contains("test exists"));
    let sided = place.harness(
        &game,
        &[
            "scaffold", "module", "--test", "LIVE.Other", "--place", "Lobby", "--side", "client",
        ],
        None,
    );
    assert_eq!(sided.status.code(), Some(2), "{}", text(&sided));
}

#[test]
fn new_testsupport_modules_pass_the_style_check() {
    if lute().is_none() {
        return;
    }
    let names = [
        "Runner",
        "PeerTiming",
        "PeerTiming.spec",
        "RemoteCensus",
        "RemoteCensus.spec",
    ];
    let scripts: Vec<Value> = names
        .iter()
        .map(|name| {
            let file = Path::new(SOURCE).join(format!("shared/test_support/{name}.luau"));
            json!({"path": format!("ReplicatedStorage/TestSupport/{name}"),
                   "class": "ModuleScript", "source": fs::read_to_string(file).unwrap()})
        })
        .collect();
    let place = Place::new(json!(scripts));
    let paths: Vec<String> = names
        .iter()
        .map(|name| format!("ReplicatedStorage/TestSupport/{name}"))
        .collect();
    let report = place.check(&paths.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(report["missing"], json!([]), "{report}");
    assert!(blocking_rules(&report).is_empty(), "{report}");
}

/// Runs `shared/test_support/Runner.luau` under Lute with a driver and a subject whose
/// sources are given, and returns the console it printed.
fn runner_console(lute: &Path, driver: &str, subject: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("runner.luau");
    let codec = include_str!("../shared/test_support/Codec.luau");
    let runner = include_str!("../shared/test_support/Runner.luau");
    let fixture = format!(
        r#"
local attributes = {{ Ready = true, Collected = true, RunId = "probe-1" }}
local tests = {{ Name = "Tests", Parent = {{ Name = "ServerScriptService" }} }}
local driver = {{ Name = "LIVE.Probe", Parent = tests, Source = {driver:?} }}
function driver:GetAttribute(name) return attributes[name] end
function driver:SetAttribute(name, value) attributes[name] = value end
local subject = {{ Name = "Shop", Parent = {{ Name = "ReplicatedStorage" }}, Source = {subject:?} }}
Runner.RunAsync(driver, {{ id = "probe", subjects = {{ subject }}, workload = function(context)
	context:check(true, "ran")
end }})
"#
    );
    fs::write(
        &script,
        format!(
            "local Codec = (function()\n{codec}\nend)()\nlocal game = {{GetService = function() return {{IsServer = function() return true end}} end}}\nlocal script = {{Parent = {{Codec = Codec, MicroProfilerCapture = {{}}}}}}\nlocal require = function(value) return value end\nlocal task = {{spawn = function(fn) local thread = coroutine.create(fn) assert(coroutine.resume(thread)) return thread end}}\nlocal Runner = (function()\n{runner}\nend)()\n{fixture}"
        ),
    )
    .unwrap();
    lute_run(lute, &script)
}

#[test]
fn runner_run_then_subject_edit_decodes_as_stale() {
    use std::os::unix::fs::PermissionsExt;
    let Some(lute) = lute() else {
        return;
    };
    let driver = "-- probe driver\nreturn nil\n";
    let subject = "local m = {}\r\nreturn m\n";
    let console = runner_console(&lute, driver, subject);
    let mut collector = Collector::new(None);
    collector.feed(&console);
    let records = collector.finish().unwrap();
    let sources: Vec<(String, String)> = records[0]
        .result
        .sources
        .iter()
        .map(|s| (s.instance.clone(), s.digest.clone()))
        .collect();
    assert_eq!(
        sources,
        [
            ("ReplicatedStorage/Shop".to_string(), digest(subject.as_bytes())),
            (
                "ServerScriptService/Tests/LIVE.Probe".to_string(),
                digest(driver.as_bytes())
            ),
        ]
    );

    let place = Place::new(json!([
        {"path": "ServerScriptService/Tests/LIVE.Probe", "class": "Script", "source": driver},
        {"path": "ReplicatedStorage/Shop", "class": "ModuleScript", "source": subject},
    ]));
    let root = place.project();
    fs::write(root.join("run.log"), &console).unwrap();
    let launcher = place.dir.path().join("studio-mcp");
    fs::write(&launcher, format!("#!/bin/sh\nexec {}\n", place.cmd())).unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let envs = [("ROBLOX_STUDIO_MCP", launcher.to_str().unwrap())];
    let args = json!({"path": "run.log", "side": "SERVER", "script": "LIVE.Probe",
                      "run": "probe-1", "studio_id": "fake"});
    let home = place.dir.path().join("home");
    let current = mcp::call_env(&root, &home, &envs, "test_decode", args.clone());
    assert_ne!(current["isError"], true, "{current}");
    assert_eq!(
        current["structuredContent"]["freshness"]["status"],
        "current",
        "{current}"
    );
    for source in current["structuredContent"]["records"][0]["result"]["sources"]
        .as_array()
        .unwrap()
    {
        assert_eq!(source["compile"], json!({"optimize": null, "native": false}), "{current}");
    }

    // An edit to the subject after the run makes the run stale.
    let mut state = place.state();
    for script in state["scripts"].as_array_mut().unwrap() {
        if script["path"] == "ReplicatedStorage/Shop" {
            script["source"] = json!("local m = { Price = 2 }\nreturn m\n");
        }
    }
    fs::write(&place.state, state.to_string()).unwrap();
    let stale = mcp::call_env(&root, &home, &envs, "test_decode", args);
    assert_eq!(stale["isError"], true, "{stale}");
    let freshness = &stale["structuredContent"]["freshness"];
    assert_eq!(freshness["status"], "stale", "{stale}");
    assert_eq!(freshness["stale"][0]["instance"], "ReplicatedStorage/Shop");
}

#[test]
fn a_jest_run_on_drafts_compares_with_editor_text() {
    use std::os::unix::fs::PermissionsExt;
    let (stored, draft) = ("return 1\n", "return 7\n");
    let place = Place::new(json!([
        {"path": "ReplicatedStorage/Price", "class": "ModuleScript", "source": stored, "editor": draft},
        {"path": "ReplicatedStorage/Shop", "class": "ModuleScript", "source": stored},
    ]));
    let root = place.project();
    let body = |source: &str| {
        let tagged = digest(source.as_bytes());
        tagged.strip_prefix("fnv1a32:").unwrap().to_string()
    };
    let payload = |text: &str, price: &str, mark: &str| {
        format!(
            "HTB2\nR\tj\tpass\t1\t0\t0\t-\n{text}S\t0\tReplicatedStorage/Price\t{}{mark}\nS\t18\tShop\t{}\n",
            body(price),
            body(stored)
        )
    };
    let mut log = String::new();
    for (run, raw) in [
        ("drafts", payload("T\teditor\n", draft, "\tdraft")),
        ("stored", payload("", stored, "")),
    ] {
        let records =
            rblx_harness::buffer::encode_records(raw.as_bytes(), "CLIENT", "JestDriver", run)
                .unwrap();
        log.push_str(&(records.join("\n") + "\n"));
    }
    fs::write(root.join("run.log"), log).unwrap();
    let launcher = place.dir.path().join("studio-mcp");
    fs::write(&launcher, format!("#!/bin/sh\nexec {}\n", place.cmd())).unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let envs = [("ROBLOX_STUDIO_MCP", launcher.to_str().unwrap())];
    let home = place.dir.path().join("home");
    let freshness = |run: &str| {
        let args = json!({"path": "run.log", "side": "CLIENT", "script": "JestDriver",
                          "run": run, "studio_id": "fake"});
        mcp::call_env(&root, &home, &envs, "test_decode", args)["structuredContent"]["freshness"]
            .clone()
    };
    let set = |key: &str, value: Value| {
        let mut state = place.state();
        state["scripts"][0][key] = value;
        fs::write(&place.state, state.to_string()).unwrap();
    };

    // Each run compares with the text it loaded.
    assert_eq!(freshness("drafts")["status"], "current");
    assert_eq!(freshness("stored")["status"], "current");
    // Committing the draft keeps the draft run current and ends the stored one.
    set("source", json!(draft));
    assert_eq!(freshness("drafts")["status"], "current");
    assert_eq!(freshness("stored")["status"], "stale");
    // A later draft makes the draft run stale.
    set("editor", json!("return 8\n"));
    let stale = freshness("drafts");
    assert_eq!(stale["status"], "stale", "{stale}");
    assert_eq!(stale["stale"][0]["instance"], "ReplicatedStorage/Price");
}

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=Harness", "-c", "user.email=harness@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "-c", "maintenance.auto=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", text(&out));
}

fn repository(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    for (path, body) in files {
        let file = dir.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, body).unwrap();
    }
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-q", "-m", "base"]);
    dir
}

fn inspect(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(BIN)
        .arg("--root")
        .arg(root)
        .args(["inspect", "diff"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn inspect_diff_compares_left_and_right_by_lines_and_tokens() {
    let base = "local m = {}\n\nfunction m.Add(a, b)\n\treturn a + b\nend\n\nreturn m\n";
    let repo = repository(&[("src/Math.luau", base)]);
    let root = repo.path();
    // Layout and comments change; the tokens do not.
    fs::write(
        root.join("src/Math.luau"),
        "local m = {} -- math helpers\n\nfunction m.Add(a, b) return a + b end\n\nreturn m\n",
    )
    .unwrap();
    let lines = inspect(root, &["--left", "HEAD:src/Math.luau", "--right", "src/Math.luau"]);
    assert_eq!(lines["mode"], "lines");
    assert_eq!(lines["equal"], false, "{lines}");
    assert_eq!(lines["hunks"][0]["left_line"], 1, "{lines}");
    let tokens = inspect(
        root,
        &["--left", "HEAD:src/Math.luau", "--right", "src/Math.luau", "--tokens"],
    );
    assert_eq!(tokens["mode"], "tokens");
    assert_eq!(tokens["equal"], true, "{tokens}");
    assert_eq!(tokens["left"]["tokens"], tokens["right"]["tokens"]);

    // A token change reports where it sits on each side.
    fs::write(
        root.join("src/Math.luau"),
        "local m = {}\n\nfunction m.Add(a, b)\n\treturn a - b\nend\n\nreturn m\n",
    )
    .unwrap();
    let changed = inspect(
        root,
        &["--left", "HEAD:src/Math.luau", "--right", "src/Math.luau", "--tokens"],
    );
    assert_eq!(changed["equal"], false, "{changed}");
    assert_eq!(changed["changes"], 1);
    let hunk = &changed["hunks"][0];
    assert_eq!(hunk["left"], "4:11", "{changed}");
    assert_eq!(hunk["right"], "4:11");
    assert_eq!(hunk["removed"], "+");
    assert_eq!(hunk["added"], "-");

    // A missing side fails instead of comparing nothing.
    let out = Command::new(BIN)
        .arg("--root")
        .arg(root)
        .args(["inspect", "diff", "--left", "HEAD:none.luau", "--right", "src/Math.luau"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
}

#[test]
#[cfg(unix)]
fn inspect_diff_compares_studio_drafts_with_stored_source() {
    use std::os::unix::fs::PermissionsExt;
    let base = "local m = {}\n\nfunction m.Add(a, b)\n\treturn a + b\nend\n\nreturn m\n";
    let draft = base.replace("a + b", "a - b").replace("return m\n", "return m -- done\n");
    let place = Place::new(json!([
        {"path": "ReplicatedStorage/Modules/Math", "class": "ModuleScript", "source": base, "editor": draft},
        {"path": "ReplicatedStorage/Modules/Same", "class": "ModuleScript", "source": base, "editor": base},
        {"path": "ServerScriptService/Big", "class": "Script", "source": "print(1)\n",
         "editor": format!("print(\"{}\")\n", "x".repeat(120_000))},
    ]));
    let root = place.project();
    fs::write(root.join("AGENTS.md"), format!("## places\n\nMain|{PLACE_ID}\nOther|7\n")).unwrap();
    fs::write(root.join("manifest.json"), "{}").unwrap();
    let launcher = place.dir.path().join("studio.sh");
    fs::write(&launcher, format!("#!/bin/sh\nexec {}\n", place.cmd())).unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let drafts = |args: &[&str]| -> (Option<i32>, Value) {
        let out = Command::new(BIN)
            .arg("--root")
            .arg(&root)
            .args(["inspect", "diff", "--studio", "--drafts"])
            .args(args)
            .env("HOME", place.dir.path().join("home"))
            .env("ROBLOX_STUDIO_MCP", &launcher)
            .env("RBLX_HARNESS_TESTING", "1")
            .output()
            .unwrap();
        let report = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", text(&out)));
        (out.status.code(), report)
    };
    let (code, report) = drafts(&["--place", "Main"]);
    assert_eq!(code, Some(0), "{report}");
    assert_eq!(place.state()["calls"], json!(["drafts:paths"]), "one Studio read");
    assert_eq!((&report["scripts"], &report["changed"]), (&json!(3), &json!(2)), "{report}");
    let math = &report["items"][0];
    assert_eq!(math["path"], "ReplicatedStorage/Modules/Math");
    assert_eq!(math["stored"], digest(base.as_bytes()));
    assert_eq!(math["draft"], digest(draft.as_bytes()));
    let hunks = math["hunks"].as_array().unwrap();
    assert_eq!(hunks.len(), 2, "{report}");
    assert_eq!((&hunks[0]["left_line"], &hunks[0]["right_line"]), (&json!(4), &json!(4)));
    assert_eq!(hunks[0]["diff"], "-\treturn a + b\n+\treturn a - b\n");
    assert_eq!(hunks[1]["left_line"], 7);
    // A change past the reply limit is named with its digests and marked as left out.
    let big = &report["items"][1];
    assert_eq!(big["path"], "ServerScriptService/Big");
    assert!(big["hunks"].is_null() && big["omitted"].is_string(), "{big}");
    assert_eq!(report["preview_complete"], false);

    let (code, one) = drafts(&["--place", "Main", "--path", "ReplicatedStorage.Modules.Math"]);
    assert_eq!((code, &one["changed"]), (Some(0), &json!(1)), "{one}");
    assert_eq!(one["preview_complete"], true, "{one}");
    let (code, missing) = drafts(&["--place", "Main", "--path", "ReplicatedStorage/Nope"]);
    assert_eq!(code, Some(2), "{missing}");
    assert_eq!(missing["missing"][0]["path"], "ReplicatedStorage/Nope");
    let (code, unnamed) = drafts(&[]);
    assert_eq!(code, Some(2), "{unnamed}");
    assert!(unnamed["error"].as_str().unwrap().contains("Main, Other"), "{unnamed}");
    // Nothing was cached.
    let cache = place.dir.path().join("home/.cache/harness");
    let left: Vec<_> = fs::read_dir(cache).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["api_globals.luau"]);
}

#[test]
#[cfg(unix)]
fn write_boilerplate_creates_modules_and_scripts_under_a_named_parent() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new(json!([
        {"path": "ServerStorage/Weapons/Sword", "class": "ModuleScript", "source": "return {}\n"},
    ]));
    let mut state = place.state();
    state["strict_parents"] = json!(true);
    state["instances"] = json!([{"path": "ReplicatedStorage/Modules", "class": "Folder"}]);
    fs::write(&place.state, state.to_string()).unwrap();
    let (root, home) = (place.project(), place.dir.path().join("home"));
    let launcher = place.dir.path().join("studio.sh");
    fs::write(&launcher, format!("#!/bin/sh\nexec {}\n", place.cmd())).unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let envs = [("ROBLOX_STUDIO_MCP", launcher.to_str().unwrap()), ("RBLX_HARNESS_TESTING", "1")];
    let write = |kind: &str, name: &str, parent: Option<&str>| {
        let mut args = json!({"kind": kind, "name": name, "studio_id": "fake"});
        if let Some(parent) = parent {
            args["parent"] = json!(parent);
        }
        mcp::call_env(&root, &home, &envs, "write_boilerplate", args)
    };
    let created = |result: &Value| result["structuredContent"].clone();
    let sword = Some("ServerStorage.Weapons.Sword");
    let module = write("module", "Damage", sword);
    let expected = json!({"path": "ServerStorage/Weapons/Sword/Damage", "created": true});
    assert_eq!(created(&module), expected, "{module}");
    assert_eq!(place.source("ServerStorage/Weapons/Sword/Damage"), "const m = {}\n\nreturn m\n");
    let again = write("module", "Damage", sword);
    assert_eq!(created(&again)["created"], false, "{again}");
    let script = write("server-script", "Server", Some("ServerStorage/Weapons/Sword"));
    assert_eq!(created(&script)["path"], "ServerStorage/Weapons/Sword/Server", "{script}");

    // The standard folder stays the default, other kinds take no parent and a missing parent
    // is named.
    let standard = write("module", "Units", None);
    assert_eq!(created(&standard)["path"], "ReplicatedStorage/Modules/Units", "{standard}");
    for (kind, parent, cause) in [
        ("service", "ServerStorage/Weapons", "parent goes with"),
        ("module", "ServerStorage/Nope", "ServerStorage/Nope/Units=parent-missing"),
    ] {
        let refused = write(kind, "Units", Some(parent));
        assert_eq!(refused["isError"], true, "{refused}");
        assert!(refused.to_string().contains(cause), "{refused}");
    }
}

#[test]
fn packages_push_git_builds_a_committed_folder() {
    let repo = repository(&[
        ("plugin/src/init.server.luau", "print(\"committed\")\n"),
        ("plugin/src/Util.luau", "return 1\n"),
        ("plugin/README.md", "notes\n"),
    ]);
    let root = repo.path();
    // An uncommitted edit stays out of the push.
    fs::write(root.join("plugin/src/Util.luau"), "return 2\n").unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let (package, commit) = rblx_harness::transfer::git_package(
        root,
        "HEAD:plugin/src",
        None,
        scratch.path(),
    )
    .unwrap();
    assert_eq!(package.name, "src");
    assert_eq!(
        fs::read_to_string(package.source.join("Util.luau")).unwrap(),
        "return 1\n"
    );
    assert_eq!(commit.len(), 40);
    let built = rblx_harness::transfer::build(&package, "git").unwrap();
    assert_eq!(built.digests.len(), 2, "{:?}", built.digests);

    let place = Place::new(json!([]));
    let out = place.harness(
        root,
        &[
            "packages", "push", "Tool", "--git", "HEAD:plugin/src", "--parent", "ServerStorage",
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(
        text(&out).contains("packages-push|PUSHED|Tool|ServerStorage.Tool|scripts=2"),
        "{}",
        text(&out)
    );
    let state = place.state();
    let pushed = state["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["path"] == "ServerStorage/Tool")
        .unwrap()
        .clone();
    assert_eq!(pushed["attributes"]["HarnessRevision"], format!("git:{commit}"));

    // A push from Git needs a parent, and a missing folder is refused.
    for args in [
        vec!["packages", "push", "--git", "HEAD:plugin/src"],
        vec!["packages", "push", "--git", "HEAD:missing", "--parent", "ServerStorage"],
    ] {
        let out = place.harness(root, &args, None);
        assert_ne!(out.status.code(), Some(0), "{args:?}: {}", text(&out));
    }
}

#[test]
fn collector_hints_that_jest_in_stopped_edit_emits_client() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let raw = "HTB2\nR\tjest-1\tpass\t2\t0\t0\t-\n";
    let records = encode_records(raw.as_bytes(), "CLIENT", "JestDriver", "jest-1").unwrap();
    fs::write(root.join("jest.log"), records.join("\n")).unwrap();
    fs::write(root.join("empty.log"), "nothing printed\n").unwrap();
    let decode = |path: &str| {
        mcp::call(
            root,
            root,
            "test_decode",
            json!({"path": path, "side": "SERVER", "script": "JestDriver", "run": "jest-1"}),
        )
    };
    let wrong_side = decode("jest.log");
    assert_eq!(wrong_side["isError"], true, "{wrong_side}");
    let message = wrong_side.to_string();
    assert!(message.contains("printed CLIENT records"), "{message}");
    assert!(message.contains("Jest in stopped Edit emits CLIENT"), "{message}");
    let missing = decode("empty.log");
    assert!(
        missing.to_string().contains("Jest in stopped Edit emits CLIENT"),
        "{missing}"
    );

    let place = Place::new(json!([]));
    let mut state = place.state();
    state["console"] = json!("nothing printed\n");
    fs::write(&place.state, state.to_string()).unwrap();
    let out = place.harness(
        &place.project(),
        &[
            "studio", "output", "--side", "SERVER", "--script", "JestDriver", "--run", "jest-1",
        ],
        None,
    );
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(
        text(&out).contains("missing output; Jest in stopped Edit emits CLIENT"),
        "{}",
        text(&out)
    );
    let client = mcp::call(
        root,
        root,
        "test_decode",
        json!({"path": "jest.log", "side": "CLIENT", "script": "JestDriver", "run": "jest-1"}),
    );
    assert_ne!(client["isError"], true, "{client}");
}

#[test]
fn profile_readers_report_invalid_json_before_schema_errors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let script = include_str!("fixtures/script-profiler-v2.json");
    let viewer = include_str!("fixtures/microprofiler-viewer-data.json");
    fs::write(root.join("cpu-cut.json"), &script[..script.len() / 2]).unwrap();
    fs::write(root.join("frames-cut.json"), &viewer[..viewer.len() / 2]).unwrap();
    fs::write(root.join("cpu-shape.json"), r#"{"Version": 2}"#).unwrap();
    let error = |tool: &str, path: &str| {
        let reply = mcp::call(root, root, tool, json!({"path": path}));
        assert_eq!(reply["isError"], true, "{reply}");
        reply["content"][0]["text"].as_str().unwrap_or("").to_string()
    };
    for (tool, path) in [
        ("script_hotspots", "cpu-cut.json"),
        ("profile_frames", "frames-cut.json"),
    ] {
        let message = error(tool, path);
        assert!(message.contains("invalid profile JSON"), "{tool}: {message}");
        assert!(message.contains("EOF while parsing"), "{tool}: {message}");
        assert!(!message.contains("missing field"), "{tool}: {message}");
    }
    let shape = error("script_hotspots", "cpu-shape.json");
    assert!(
        shape.contains("expected a Roblox Script Profiler v2 JSON export")
            && shape.contains("missing field"),
        "{shape}"
    );
}

/// Runs `shared/test_support/<module>.spec.luau` under Lute with a small Jest shim and returns
/// the passed and failed test counts with the console.
fn run_spec(lute: &Path, module: &str) -> (usize, usize, String) {
    let dir = tempfile::tempdir().unwrap();
    let source =
        fs::read_to_string(Path::new(SOURCE).join(format!("shared/test_support/{module}.luau")))
            .unwrap();
    let spec = fs::read_to_string(
        Path::new(SOURCE).join(format!("shared/test_support/{module}.spec.luau")),
    )
    .unwrap();
    let shim = r#"
local passed, failed = 0, 0
local function expect(actual)
	return {
		toBe = function(expected)
			if actual ~= expected then
				error(string.format("expected %s, got %s", tostring(expected), tostring(actual)), 2)
			end
		end,
		toBeCloseTo = function(expected, digits)
			if math.abs(actual - expected) >= 10 ^ -(digits or 2) / 2 then
				error(string.format("expected %s near %s", tostring(actual), tostring(expected)), 2)
			end
		end,
	}
end
local JestGlobals = {
	describe = function(_, body) body() end,
	test = function(name, body)
		local ok, why = pcall(body)
		if ok then passed += 1 else failed += 1 print("FAIL|" .. name .. "|" .. tostring(why)) end
	end,
	expect = expect,
}
local services = { ReplicatedStorage = { Packages = { JestGlobals = JestGlobals } }, Workspace = {} }
local game = { GetService = function(_, name) return services[name] end }
local require = function(value) return value end
"#;
    let file = dir.path().join("spec.luau");
    fs::write(
        &file,
        format!(
            "{shim}local module = (function()\n{source}\nend)()\nlocal script = {{ Parent = {{ {module} = module }} }}\n;(function()\n{spec}\nend)()\nprint(\"DONE|\" .. passed .. \"|\" .. failed)\n"
        ),
    )
    .unwrap();
    let console = lute_run(lute, &file);
    let done = console
        .lines()
        .find_map(|l| l.strip_prefix("DONE|"))
        .unwrap_or_else(|| panic!("{console}"));
    let (passed, failed) = done.split_once('|').unwrap();
    (passed.parse().unwrap(), failed.parse().unwrap(), console)
}

#[test]
fn remotecensus_spec_flags_unreliable_sends_over_900_bytes() {
    let Some(lute) = lute() else {
        return;
    };
    let (passed, failed, console) = run_spec(&lute, "RemoteCensus");
    assert_eq!((passed, failed), (3, 0), "{console}");
}

#[test]
fn peertiming_spec_summarizes_two_sided_latency() {
    let Some(lute) = lute() else {
        return;
    };
    let (passed, failed, console) = run_spec(&lute, "PeerTiming");
    assert_eq!((passed, failed), (2, 0), "{console}");
}
