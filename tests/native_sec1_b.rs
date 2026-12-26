use rblx_harness::{
    checks::{check_source_set, SourceCheck},
    source::{SourceEntry, SourceSet},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
};

#[path = "support/bridge.rs"]
mod bridge;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn lute_or_unrun(what: &str) -> Option<std::path::PathBuf> {
    let lute = rblx_harness::gates::bundled_tool("lute");
    if lute.is_file() {
        Some(lute)
    } else {
        println!("UNRUN|{what} requires tools/bin/lute");
        None
    }
}

/// The Luau a generator printed, run in an otherwise empty directory.
fn generate_in(dir: &Path, args: &[&str], stdin: Option<&[u8]>) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(stdin.unwrap_or_default()).unwrap();
    drop(pipe);
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "harness failed: {}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

fn entry(instance_path: String, class_name: &str, text: String) -> SourceEntry {
    SourceEntry {
        instance_path,
        class_name: class_name.into(),
        run_context: (class_name != "ModuleScript").then(|| "Legacy".to_string()),
        digest: rblx_harness::source_digest::digest(text.as_bytes()),
        text: Arc::from(text),
    }
}

#[test]
fn hot_reload_invoke_calls_live_singleton_functions() {
    let Some(lute) = lute_or_unrun("hot reload invoke fixture") else {
        return;
    };
    let cwd = tempfile::tempdir().unwrap();
    let dir = cwd.path();
    let target = r#"["ReplicatedStorage", "Shop"]"#;
    let gen = |action: &str, extra: &[&str], stdin: Option<&[u8]>| {
        let mut args = vec!["studio", "reload", action, "--side", "Server", "--session", "HRI"];
        args.extend(extra);
        generate_in(dir, &args, stdin)
    };
    let call = |kind: &str, name: &str, args: &str, wait: &str| {
        gen(
            "invoke",
            &["--path", target, kind, name, "--args", "-", "--wait", wait],
            Some(args.as_bytes()),
        )
    };
    let slow = call("--method", "Slow", "[]", "0");
    let id = slow
        .split("RequestId = \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap()
        .to_string();
    let commands = [
        ("bootstrap", gen("bootstrap", &["--wait", "0"], None)),
        ("status", gen("status", &[], None)),
        ("buy", call("--method", "Buy", "[2]", "5")),
        ("echo", call("--function", "Echo", r#"[null, "x"]"#, "5")),
        ("shape", call("--function", "Shape", "[]", "5")),
        ("slow", slow),
        ("collect", gen("invoke", &["--request", &id, "--wait", "0"], None)),
        ("broken", call("--method", "Broken", "[]", "5")),
        ("missing", call("--method", "Missing", "[]", "5")),
        ("unknown", gen("invoke", &["--request", "unknown", "--wait", "0"], None)),
        ("again", call("--method", "Buy", "[2]", "5")),
    ];
    let echo = &commands[3].1;
    assert!(echo.contains("Args = {[\"1\"] = nil, [\"2\"] = \"x\"}, ArgCount = 2"), "{echo}");
    assert!(echo.contains("Method = false") && commands[2].1.contains("Method = true"));

    // Invoke refuses patch inputs, a second member, out-of-range waits and a request ID beside
    // a call. The removed actions are gone.
    let path = ["--path", target];
    for (action, extra) in [
        ("invoke", vec!["--method", "Buy", "--function", "Buy"]),
        ("invoke", vec![]),
        ("invoke", vec!["--method", "Buy", "--revision", "0"]),
        ("invoke", vec!["--method", "Buy", "--wait", "31"]),
        ("invoke", vec!["--method", "Buy", "--args", "{}"]),
        ("invoke", vec!["--request", &id]),
        ("invoke-only", vec!["--request", "bad id"]),
        ("result", vec!["--request", &id]),
        ("poll", vec![]),
        ("status", vec!["--method", "Buy"]),
    ] {
        let (action, with_path) = match action {
            "invoke-only" => ("invoke", false),
            other => (other, other != "result" && other != "poll"),
        };
        let mut args = vec!["studio", "reload", action, "--side", "Server", "--session", "HRI"];
        if with_path {
            args.extend(path);
        }
        args.extend(extra.iter());
        let output = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(&args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?} accepted");
    }
    assert!(fs::read_dir(dir).unwrap().next().is_none(), "files written");

    let text = bridge::run(
        &lute,
        include_str!("fixtures/hot_reload_invoke.luau"),
        &commands,
        json!({}),
    );
    for marker in [
        "HRI method pass",
        "HRI values pass",
        "HRI running pass",
        "HRI pass",
    ] {
        assert!(text.contains(marker), "{marker}: {text}");
    }
}

#[test]
fn reload_run_gui_and_watch_work_in_a_live_client_bridge() {
    let cwd = tempfile::tempdir().unwrap();
    let dir = cwd.path();
    fs::create_dir(dir.join(".probes")).unwrap();
    for (name, text) in [
        ("first", "local letter = \"a\"\nlocal Shop = require(game:GetService(\"ReplicatedStorage\").Shop)"),
        ("second", "return Shop:Buy(Config.Amount), letter .. \"b\"\n"),
        ("broken", "local gone = nil\nreturn gone.Value\n"),
        ("syntax", "local x = 1\nlocal = 3\n"),
    ] {
        fs::write(dir.join(format!(".probes/{name}.luau")), text).unwrap();
    }
    let gen = |action: &str, extra: &[&str], stdin: Option<&[u8]>| {
        let mut args = vec!["studio", "reload", action, "--side", "Client", "--session", "HRL"];
        args.extend(extra);
        generate_in(dir, &args, stdin)
    };
    let door = ["--path", r#"["ReplicatedStorage", "Door"]"#];
    let run = |files: &[&str], config: &str| {
        let mut args = vec!["--config", "-", "--wait", "0"];
        for file in files {
            args.extend(["--file", file]);
        }
        gen("run", &args, Some(config.as_bytes()))
    };
    let commands = [
        ("bootstrap", gen("bootstrap", &["--wait", "0"], None)),
        ("run", run(&[".probes/first.luau", ".probes/second.luau"], r#"{"Amount": 7}"#)),
        ("broken", run(&[".probes/first.luau", ".probes/broken.luau"], "{}")),
        ("syntax", run(&[".probes/syntax.luau"], "[]")),
        ("gui", gen("gui", &[], None)),
        ("gui_filter", gen("gui", &["--filter", "LIST/buy"], None)),
        ("gui_page", gen("gui", &["--offset", "1", "--limit", "1"], None)),
        (
            "watch",
            gen(
                "watch",
                &[&door[..], &["--signal", "Touched", "--property", "Open", "--attribute", "Locked"]]
                    .concat(),
                None,
            ),
        ),
        ("watch_missing", gen("watch", &[&door[..], &["--signal", "Opened"]].concat(), None)),
        ("watch_read", gen("watch", &[], None)),
        ("watch_page", gen("watch", &["--since", "1", "--limit", "1"], None)),
        ("watch_stop", gen("watch", &["--stop"], None)),
    ];

    for (action, side, extra) in [
        ("run", "Client", vec![]),
        ("run", "Client", vec!["--file", "probes/first.luau"]),
        ("run", "Client", vec!["--file", ".probes/../first.luau"]),
        ("run", "Client", vec!["--file", ".probes/missing.luau"]),
        ("run", "Client", vec!["--file", ".probes/first.luau", "--config", "{"]),
        ("gui", "Server", vec![]),
        ("gui", "Client", vec!["--limit", "201"]),
        ("watch", "Client", door.to_vec()),
        ("watch", "Client", vec!["--signal", "Touched"]),
        ("watch", "Client", vec!["--path", door[1], "--signal", "Touched", "--stop"]),
    ] {
        let mut args = vec!["studio", "reload", action, "--side", side, "--session", "HRL"];
        args.extend(extra);
        let output = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(&args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?} accepted");
        assert!(output.stdout.is_empty(), "{args:?} printed Luau");
    }

    let Some(lute) = lute_or_unrun("live client bridge fixture") else {
        return;
    };
    let text = bridge::run(
        &lute,
        include_str!("fixtures/hot_reload_live.luau"),
        &commands,
        json!({}),
    );
    // The files start on line 2 of the joined module, each on a line of its own.
    for marker in [":5: attempt to index nil", ":3: Expected identifier"] {
        assert!(text.contains(marker), "{marker}: {text}");
    }
    for marker in ["HRL run pass", "HRL gui pass", "HRL watch pass"] {
        assert!(text.contains(marker), "{marker}: {text}");
    }
}

#[test]
fn source_run_loads_draft_modules_in_stopped_edit() {
    let cwd = tempfile::tempdir().unwrap();
    let dir = cwd.path();
    let run = |module: &str, kind: &str, name: &str, args: &str| {
        let path = json!(["ReplicatedStorage", module]).to_string();
        generate_in(
            dir,
            &["studio", "source", "run", "--path", &path, kind, name, "--args", "-"],
            Some(args.as_bytes()),
        )
    };
    let commands = [
        ("total", run("Shop", "--function", "Total", "[3, null]")),
        ("method", run("Shop", "--method", "IsSelf", "[]")),
        ("broken", run("Broken", "--function", "Run", "[]")),
        ("uses", run("Uses", "--function", "Run", "[]")),
        ("loop", run("Loop", "--function", "Run", "[]")),
        ("raises", run("Raises", "--function", "Run", "[]")),
    ];
    assert!(!commands[0].1.contains("Target.Source = "));
    assert!(fs::read_dir(dir).unwrap().next().is_none(), "files written");
    let Some(lute) = lute_or_unrun("draft loader fixture") else {
        return;
    };
    let text = bridge::run(
        &lute,
        include_str!("fixtures/hot_reload_drafts.luau"),
        &commands,
        json!({}),
    );
    for marker in ["HRD draft pass", "HRD failure pass", "HRD pass"] {
        assert!(text.contains(marker), "{marker}: {text}");
    }
}

/// Blocking style findings the harness's own Luau keeps on purpose, by file and rule.
const KEPT: &[(&str, &str, usize, &str)] = &[
    (
        "tools/hot_reload/Bridge.server.luau",
        "WRIT35",
        5,
        "the bridge requires the live target and its candidates by Instance",
    ),
    (
        "tools/hot_reload/Drafts.luau",
        "WRIT35",
        2,
        "the draft loader requires a compiled copy, and what a module asked for when it is no script",
    ),
    (
        "shared/test_support/MicroProfilerCapture.luau",
        "WRIT35",
        1,
        "the MicroProfiler package is optional and found at run time",
    ),
];
/// Files whose restyle is owned elsewhere; every other module in the folders is checked.
const PENDING: &[&str] = &[];
const ADVISORY: &[&str] = &[
    "WRIT49", "WRIT52", "WRIT53", "WRIT54", "WRIT55", "WRIT56", "WRIT57", "WRIT59", "WRIT60",
    "WRIT61", "WRIT62", "WRIT63",
];

#[test]
fn harness_luau_passes_its_style_check() {
    if lute_or_unrun("harness Luau style check").is_none() {
        return;
    }
    if !rblx_harness::gates::cache()
        .join("api_globals.luau")
        .is_file()
    {
        println!("UNRUN|harness Luau style check requires the API globals cache (harness api --emit-globals)");
        return;
    }
    // Each file sits where the harness puts it in Studio.
    let mut files = BTreeMap::new();
    for (folder, parent) in [
        ("tools/hot_reload", "ServerScriptService/__HarnessHotReload_Check"),
        ("shared/test_support", "ReplicatedStorage/TestSupport"),
    ] {
        for item in fs::read_dir(Path::new(ROOT).join(folder)).unwrap() {
            let name = item.unwrap().file_name().to_string_lossy().into_owned();
            let relative = format!("{folder}/{name}");
            let Some(stem) = name.strip_suffix(".luau") else {
                continue;
            };
            if PENDING.contains(&relative.as_str()) {
                continue;
            }
            let (stem, class) = if let Some(s) = stem.strip_suffix(".server") {
                (s, "Script")
            } else if let Some(s) = stem.strip_suffix(".client") {
                (s, "LocalScript")
            } else {
                (stem, "ModuleScript")
            };
            let text = fs::read_to_string(Path::new(ROOT).join(&relative)).unwrap();
            files.insert(format!("{parent}/{stem}"), (relative, class, text));
        }
    }
    assert!(files.len() >= 6, "{:?}", files.keys());
    let set = SourceSet {
        place_id: 4243,
        entries: files
            .iter()
            .map(|(path, (_, class, text))| entry(path.clone(), class, text.clone()))
            .collect(),
    };
    let families = check_source_set(
        &set,
        &SourceCheck {
            families: vec!["style".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let family = &families[0];
    assert_ne!(family.status, 3, "{}{}", family.stdout, family.stderr);
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut lines = Vec::new();
    for f in &family.findings {
        if ADVISORY.contains(&f.id.as_str()) {
            continue;
        }
        let file = &files[&f.instance_path].0;
        *counts.entry((file.clone(), f.id.clone())).or_default() += 1;
        lines.push(format!("{file}:{} {} {}", f.line, f.id, f.subject));
    }
    for (file, id, count, reason) in KEPT {
        let found = counts
            .remove(&(file.to_string(), id.to_string()))
            .unwrap_or(0);
        assert_eq!(found, *count, "{file} {id} ({reason}): {lines:#?}");
    }
    assert!(counts.is_empty(), "{counts:?}\n{lines:#?}");
}

/// A public function typed with `any` gets an advisory, not an error.
#[test]
fn module_rules_note_any_in_public_types() {
    if lute_or_unrun("module rules").is_none() {
        return;
    }
    let loose = "-- Joins values.\nlocal m = {}\n\nfunction m.Join(a: any, b: string): string\n\treturn b\nend\n\nfunction m.Read(key: string): { [string]: any }\n\treturn {}\nend\n\nfunction m.Fine(a: string): string\n\treturn a\nend\n\nreturn m\n";
    let set = SourceSet {
        place_id: 1,
        entries: vec![entry(
            "ReplicatedStorage/Packages/Loose".into(),
            "ModuleScript",
            loose.into(),
        )],
    };
    let families = check_source_set(
        &set,
        &SourceCheck {
            families: vec!["modules".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let family = &families[0];
    assert_eq!(family.status, 0, "{}{}", family.stdout, family.stderr);
    let found: Vec<_> = family
        .findings
        .iter()
        .map(|f| (f.id.as_str(), f.line))
        .collect();
    assert_eq!(found, vec![("WRIT68", 4), ("WRIT68", 8)], "{found:?}");
    assert!(family.stdout.starts_with("module_audit: NOTED"), "{}", family.stdout);
    let selected = vec!["ReplicatedStorage/Packages/Loose".to_string()];
    let errors = rblx_harness::docs::module_errors(&set, selected, &|p| p.to_string());
    assert!(errors.is_empty(), "{errors:?}");
}

/// Regenerating the shipped PlayerData pair with an unchanged value reproduces Default,
/// Development and Typed byte for byte.
#[test]
fn player_data_generator_round_trips_the_shipped_modules() {
    let Some(lute) = lute_or_unrun("PlayerData generator") else {
        return;
    };
    let dir = Path::new(ROOT).join("packages/ServerScriptService/Services/PlayerData");
    let read = |name: &str| fs::read_to_string(dir.join(format!("{name}.luau"))).unwrap();
    let run = rblx_harness::studio_write::run_lute_loopback(
        &lute,
        &Path::new(ROOT).join("tools/data_write/data_write_core.luau"),
        &json!({
            "keypath": "Matchmaking.Elo",
            "default": "1000",
            "dev": "1180",
            "current_default": read("Default"),
            "current_dev": read("Development"),
        }),
        std::time::Duration::from_secs(60),
    )
    .unwrap();
    assert!(run.success && run.stdout.starts_with("OK"), "{}{}", run.stdout, run.stderr);
    let posted = run.posted.unwrap();
    for (key, name) in [("default", "Default"), ("dev", "Development"), ("typed", "Typed")] {
        assert_eq!(posted[key].as_str().unwrap(), read(name), "{name}");
    }
    let typed = read("Typed");
    assert!(typed.contains("function m.Gifts(player: Player): typeof(Default.Gifts)"));
    assert!(!typed.contains("local "), "{typed}");
}
