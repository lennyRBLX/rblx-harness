#[path = "support/mcp.rs"]
mod mcp;

use rblx_harness::buffer::{decode, encode_records, Collector};
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    fs,
    path::Path,
    process::{Command, Output, Stdio},
};

fn cli(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_harness"))
        .arg("--root")
        .arg(root)
        .args(args)
        .env("HOME", root)
        .output()
        .unwrap()
}
fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).unwrap()
}
fn response(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
        panic!(
            "stdout: {} stderr: {}",
            stdout(out),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}
fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn project_validation_boot_output_and_verification_selection() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(
        root.join("manifest.json"),
        r#"{"schema":1,"places":["Main"],"assets":["plugin","unknown"]}"#,
    )
    .unwrap();
    let errors = rblx_harness::project_gate::validate(root);
    assert!(errors
        .iter()
        .any(|e| e.contains("marker: .roblox is absent")));
    assert!(errors
        .iter()
        .any(|e| e == "manifest has unknown assets: plugin, unknown"), "{errors:?}");
    let boot = cli(root, &["studio", "boot"]);
    assert_eq!(boot.status.code(), Some(3));
    let verdict = response(&boot);
    assert_eq!(verdict["pass"], false);
    assert_eq!(verdict["environment"]["cause"], "no-places");

    // Only what came after the first console read counts, also when the console dropped its first
    // lines or cut one short.
    use rblx_harness::studio::new_console_lines;
    let before = "one\ntwo\nthree\n";
    assert_eq!(new_console_lines(before, "one\ntwo\nthree\nfour\n"), ["four"]);
    assert_eq!(new_console_lines(before, "two\nthree\nfour\nfive\n"), ["four", "five"]);
    assert!(new_console_lines(before, before).is_empty());
    assert_eq!(new_console_lines(before, "seven\neight\n"), ["seven", "eight"]);
    assert_eq!(new_console_lines("", "one\n"), ["one"]);
    let long = "x".repeat(20_000);
    let cut = format!("wo\nthree\n{long}");
    assert_eq!(new_console_lines(before, &cut), [long.as_str()]);
    // Below the limit no line is cut, so a shorter first line is a new one.
    assert_eq!(new_console_lines(before, "wo\nthree\nfour\n"), ["wo", "three", "four"]);

    let list = cli(
        root,
        &["check", "harness", "--list", "--case", "BOOT OUTPUT"],
    );
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    assert_eq!(
        stdout(&list).trim(),
        "project validation, boot output, and verification selection"
    );
    let missing = cli(
        root,
        &[
            "check",
            "harness",
            "--list",
            "--case",
            "no-such-workflow-xyz",
        ],
    );
    assert_eq!(missing.status.code(), Some(2));
}

#[test]
fn session_audit_bounded_context_and_console_deltas() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let home = root.join("codex");
    fs::create_dir_all(home.join("sessions")).unwrap();
    fs::create_dir_all(home.join("archived_sessions")).unwrap();
    let call = json!({"type":"response_item","payload":{"type":"function_call","call_id":"c1","name":"read","arguments":"abcd"}});
    let output = json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"abcdefgh"}});
    let meta = json!({"type":"session_meta","payload":{"id":"root","cwd":"/tmp/TargetProject"}});
    fs::write(
        home.join("sessions/root.jsonl"),
        format!("{meta}\n{call}\n{output}\nnot-json\n"),
    )
    .unwrap();
    let child = json!({"type":"session_meta","payload":{"id":"child","parent_thread_id":"root","cwd":"/elsewhere"}});
    fs::write(
        home.join("archived_sessions/child.jsonl"),
        format!("{child}\n{call}\n"),
    )
    .unwrap();
    let unrelated = json!({"type":"session_meta","payload":{"id":"other","cwd":"/other"}});
    fs::write(home.join("sessions/other.jsonl"), format!("{unrelated}\n")).unwrap();
    let stem = root.join("audit");
    let args: Vec<OsString> = vec![
        "--project".into(),
        "targetproject".into(),
        "--codex-home".into(),
        home.into_os_string(),
        "--output".into(),
        stem.clone().into_os_string(),
    ];
    assert_eq!(rblx_harness::session::run(&args).unwrap(), 0);
    let report: Value =
        serde_json::from_slice(&fs::read(stem.with_extension("json")).unwrap()).unwrap();
    assert_eq!(report["coverage"]["session_files"], 2);
    assert_eq!(report["coverage"]["agent_sessions"], 1);
    assert_eq!(report["coverage"]["copied_calls_removed"], 1);
    assert_eq!(report["coverage"]["calls_missing_output"], 0);
    assert_eq!(
        report["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["malformed_lines"].as_u64().unwrap())
            .sum::<u64>(),
        1
    );
    fs::write(root.join("source.luau"), "one\n").unwrap();
    let outside = mcp::call(root, root, "debug_console", json!({"path":"../outside"}));
    assert_eq!(outside["isError"], true);
    assert!(!cli(root, &["inspect", "read", "--file", "source.luau"])
        .status
        .success());
    git(root, &["init", "-q"]);
    git(
        root,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "base",
            "--allow-empty",
        ],
    );
    let diff = ["diff", "--path", "source.luau"];
    let first_diff = response(&cli(root, &[&["inspect"][..], &diff].concat()));
    let artifact = first_diff["artifact"].as_str().unwrap();
    assert!(Path::new(artifact).is_file());
    let reused = response(&cli(
        root,
        &[&["inspect", "--since", artifact][..], &diff].concat(),
    ));
    assert!(reused["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["path"] == "source.luau" && i["unchanged_from"] == artifact));
    let log = root.join("console.log");
    fs::write(&log, "old line\n").unwrap();
    let logstr = log.to_str().unwrap();
    let first = cli(root, &["studio", "output", "--input", logstr]);
    assert!(first.status.success());
    let first_text = stdout(&first);
    let artifact = first_text
        .lines()
        .find_map(|l| l.strip_prefix("OUTPUT|baseline|artifact="))
        .unwrap();
    fs::write(&log, "old line\nnew line\n").unwrap();
    let second = cli(
        root,
        &["studio", "output", "--input", logstr, "--since", artifact],
    );
    let text = stdout(&second);
    assert!(second.status.success());
    assert!(text.contains("new line"));
    assert!(!text.contains("old line"));
    assert!(text.contains("OUTPUT|append|"));
    fs::write(&log, "rotated\n").unwrap();
    let rotated = cli(
        root,
        &["studio", "output", "--input", logstr, "--since", artifact],
    );
    assert!(stdout(&rotated).contains("OUTPUT|reset-or-rotation|"));
}

#[test]
fn local_atc_overlap_concurrent_scope_leases_and_lifecycle_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    let spawn = |owner: &str| {
        Command::new(env!("CARGO_BIN_EXE_harness"))
            .arg("--root")
            .arg(root)
            .args(["coord", "begin", "--owner", owner, "--path", "src"])
            .env("HOME", root)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let a = spawn("one");
    let b = spawn("two");
    let a = a.wait_with_output().unwrap();
    let b = b.wait_with_output().unwrap();
    let va = response(&a);
    let vb = response(&b);
    assert!(matches!(
        (va["state"].as_str(), vb["state"].as_str()),
        (Some("owned"), Some("busy")) | (Some("busy"), Some("owned"))
    ));
    let (owner, lease) = if va["state"] == "owned" {
        ("one", va["lease"].as_i64().unwrap())
    } else {
        ("two", vb["lease"].as_i64().unwrap())
    };
    let lease = lease.to_string();
    let nested = cli(
        root,
        &[
            "coord",
            "check",
            "--owner",
            owner,
            "--lease",
            &lease,
            "--path",
            "src/nested",
        ],
    );
    assert_eq!(response(&nested)["state"], "owned");
    let outside = cli(
        root,
        &[
            "coord",
            "check",
            "--owner",
            owner,
            "--lease",
            &lease,
            "--path",
            "src-other",
        ],
    );
    assert_eq!(response(&outside)["state"], "outsideScope");
    let disjoint = cli(
        root,
        &["coord", "begin", "--owner", "third", "--path", "src-other"],
    );
    assert_eq!(response(&disjoint)["state"], "owned");
    let invalid = cli(
        root,
        &["coord", "begin", "--owner", "fourth", "--path", "../escape"],
    );
    assert_eq!(response(&invalid)["state"], "unknown");
    assert_eq!(
        response(&cli(
            root,
            &["coord", "end", "--owner", owner, "--lease", &lease]
        ))["state"],
        "ended"
    );
    assert_eq!(
        response(&cli(
            root,
            &["coord", "check", "--owner", owner, "--lease", &lease]
        ))["state"],
        "stale"
    );
    assert_eq!(
        response(&cli(root, &["coord", "check", "--path", "src"]))["state"],
        "clear"
    );
}

#[test]
fn studio_scope_leases_conflict_across_worktrees() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main");
    fs::create_dir(&main).unwrap();
    git(&main, &["init", "-q"]);
    fs::write(main.join("README.md"), "x\n").unwrap();
    git(&main, &["add", "."]);
    git(
        &main,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-qm",
            "init",
        ],
    );
    let other = dir.path().join("other");
    git(&main, &["worktree", "add", "-q", other.to_str().unwrap()]);
    let other = other.canonicalize().unwrap();
    let begin = |root: &Path, owner: &str, instance: &str| {
        response(&cli(
            root,
            &[
                "coord", "begin", "--owner", owner, "--place-id", "42", "--instance", instance,
            ],
        ))
    };
    let first = begin(&main, "one", "ServerScriptService/Services/Shop");
    assert_eq!(first["state"], "owned", "{first}");
    assert_eq!(first["snapshot"]["status"], "unmapped", "{first}");
    // The same place is shared, so a nested scope from another worktree is busy.
    let second = begin(&other, "two", "ServerScriptService/Services/Shop/Cart");
    assert_eq!(second["state"], "busy", "{second}");
    assert_eq!(second["owners"], json!(["one"]));
    // A disjoint instance path, or a file path in another worktree, stays free.
    assert_eq!(begin(&other, "three", "ServerScriptService/Services/Bank")["state"], "owned");
    let files = cli(&other, &["coord", "begin", "--owner", "four", "--path", "src"]);
    assert_eq!(response(&files)["state"], "owned");
    let checked = cli(
        &other,
        &["coord", "check", "--place-id", "42", "--instance", "ServerScriptService/Services"],
    );
    assert_eq!(response(&checked)["state"], "busy");
    let bad = begin(&main, "five", "ServerScriptService//Shop");
    assert_eq!(bad["state"], "unknown");
}

#[test]
fn leases_work_outside_git_and_studio_scopes_conflict_across_projects() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap().join("home");
    let project = |name: &str| {
        let root = home.parent().unwrap().join(name);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("AGENTS.md"), "").unwrap();
        fs::write(root.join("manifest.json"), "{}").unwrap();
        root
    };
    let (plain, second, repo) = (project("plain"), project("second"), project("repo"));
    git(&repo, &["init", "-q"]);
    let run = |root: &Path, args: &[&str], stdin: Option<Value>| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
            .arg("--root")
            .arg(root)
            .args(args)
            .env("HOME", &home)
            .env_remove("CODEX_THREAD_ID")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        if let Some(event) = stdin {
            std::io::Write::write_all(&mut input, event.to_string().as_bytes()).unwrap();
        }
        drop(input);
        response(&child.wait_with_output().unwrap())
    };
    let coord = |root: &Path, args: &[&str]| run(root, &[&["coord"], args].concat(), None);
    let instance = |owner: &str, root: &Path, place: &str, path: &str| {
        coord(root, &["begin", "--owner", owner, "--place-id", place, "--instance", path])
    };

    // File scopes: held, refused with the holder, separate per project, and ended.
    assert_eq!(coord(&plain, &["check", "--path", "src"])["state"], "clear");
    assert!(!home.join(".cache").exists(), "a check created a store");
    let files = coord(&plain, &["begin", "--owner", "one", "--path", "src"]);
    assert_eq!(files["state"], "owned", "{files}");
    assert!(!plain.join(".git").exists());
    let stores: Vec<_> = fs::read_dir(home.join(".cache/harness/coord")).unwrap().collect();
    assert_eq!(stores.len(), 2, "{stores:?}");
    let busy = coord(&plain, &["begin", "--owner", "two", "--path", "src/shop"]);
    assert_eq!((&busy["state"], &busy["owners"]), (&json!("busy"), &json!(["one"])), "{busy}");
    let cause = busy["error"].as_str().unwrap();
    assert!(cause.contains("one holds src") && cause.contains("expires in"), "{cause}");
    assert_eq!(coord(&second, &["begin", "--owner", "two", "--path", "src"])["state"], "owned");
    let lease = files["lease"].to_string();
    assert_eq!(coord(&plain, &["check", "--owner", "one", "--lease", &lease])["state"], "owned");
    assert_eq!(coord(&plain, &["end", "--owner", "one", "--lease", &lease])["state"], "ended");
    assert_eq!(coord(&plain, &["check", "--path", "src"])["state"], "clear");

    // One place is shared by projects with and without Git, in both directions.
    let shop = "ServerScriptService/Services/Shop";
    assert_eq!(instance("three", &plain, "42", shop)["state"], "owned");
    let nested = instance("four", &repo, "42", &format!("{shop}/Cart"));
    assert_eq!((&nested["state"], &nested["owners"]), (&json!("busy"), &json!(["three"])), "{nested}");
    assert!(nested["error"].as_str().unwrap().contains(plain.to_str().unwrap()), "{nested}");
    assert_eq!(instance("four", &repo, "43", shop)["state"], "owned");
    let listed = coord(&second, &["check", "--place-id", "43", "--instance", shop]);
    assert_eq!(listed["owners"], json!(["four"]), "{listed}");

    // Cleanup from a project subfolder releases the agent's leases for every project.
    let event = json!({"hook_event_name": "SessionEnd", "session_id": "three",
        "cwd": plain.join("src")});
    assert_eq!(run(&plain, &["hook", "coord"], Some(event)), json!({}));
    assert_eq!(instance("five", &repo, "42", &format!("{shop}/Cart"))["state"], "owned");
    // A deleted project does not hold a place.
    fs::remove_dir_all(repo.join(".git")).unwrap();
    assert_eq!(instance("six", &second, "42", shop)["state"], "owned");

    // Outside Git the drive hook holds its lease too, and each refusal names its cause.
    let drive = |session: &str| {
        let event = json!({"hook_event_name": "PreToolUse", "session_id": session, "cwd": plain,
            "tool_name": "mcp__Roblox_Studio__start_stop_play", "tool_input": {"is_start": true}});
        run(&plain, &["hook", "drive"], Some(event))
    };
    assert_eq!(drive("a"), json!({}));
    assert_eq!(drive("b")["hookSpecificOutput"]["permissionDecision"], "deny");
    let failed = run(&plain, &["hook", "coord"], Some(json!({"hook_event_name": "SessionEnd"})));
    assert!(failed["systemMessage"].as_str().unwrap().contains("names no agent"), "{failed}");
    for (args, cause) in [
        (&["begin", "--owner", "x", "--path", "../up"][..], "\"../up\""),
        (&["begin", "--owner", "x y", "--path", "src"], "invalid owner"),
        (&["begin", "--owner", "x"], "1 to 100 scopes"),
        (&["begin", "--owner", "x", "--path", "src", "--ttl", "5"], "--ttl"),
        (&["end", "--owner", "x"], "--lease"),
        (&["check", "--owner", "x", "--lease", "99"], "holds no lease 99"),
    ] {
        let answer = coord(&plain, args);
        assert!(answer["error"].as_str().unwrap_or("").contains(cause), "{args:?}: {answer}");
    }
}

#[test]
fn test_decode_reads_a_saved_output_result_through_its_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let raw = b"HTB1\nR\tcase\tpass\t1\t0\t0\t-\n";
    let lines = encode_records(raw, "SERVER", "Test", "run1").unwrap();
    // The console has rotated past the run; the snapshot kept its lines.
    let snapshot = json!({"schema": "harness-console-v1", "console": "later noise", "transport": lines, "errors": []});
    let console = root.join(".cache/harness/console");
    fs::create_dir_all(&console).unwrap();
    let artifact = console.join("saved.json");
    fs::write(&artifact, snapshot.to_string()).unwrap();
    fs::write(root.join("result.txt"), format!("a line\nOUTPUT|append|artifact={}\n", artifact.display())).unwrap();
    fs::write(root.join("copy.json"), snapshot.to_string()).unwrap();
    for path in ["result.txt", "copy.json"] {
        let args = json!({"path": path, "side": "SERVER", "script": "Test", "run": "run1"});
        let answer = mcp::call(&root, &root, "test_decode", args);
        assert_eq!(answer["structuredContent"]["records"][0]["result"]["passed"], 1, "{path}: {answer}");
    }
}

#[test]
fn test_buffer_capture_coverage_collection_and_cleanup_boundaries() {
    let raw = b"HTB1\nR\tcase\tpass\t1\t0\t0\t-\nM\trun\tload\tscript\t2\t15\t10\t8\t1\t0\t100\nP\trun\tload\tscript\t2\t10\nM\tcandidate\tload\tscript\t2\t10\t5\t8\t0\t0\t100\n";
    let mut large = String::from("HTB1\nR\tcase\tpass\t1\t0\t0\t-\n");
    for i in 0..20 {
        large.push_str(&format!(
            "M\tmethod{i}\tload\tscript\t1\t5\t5\t8\t0\t0\t0\n"
        ));
    }
    let chunks = encode_records(large.as_bytes(), "SERVER", "Test", "large").unwrap();
    assert!(chunks.len() > 1);
    let mut partial = Collector::new(None);
    partial.feed(&chunks[0]);
    assert!(partial.finish().is_err());
    let mut complete = Collector::new(None);
    for chunk in chunks.iter().rev() {
        complete.feed(chunk);
    }
    assert_eq!(complete.finish().unwrap()[0].result.metrics.len(), 20);
    let parsed = decode(raw).unwrap();
    assert_eq!(parsed.passed, 1);
    assert_eq!(parsed.metrics[0].spikes, vec![(2, 10)]);
    assert!(decode(b"HTB1\nR\tcase\tpass\t0\t0\t0\t-\n").is_err());
    assert!(decode(b"HTB1\nR\tcase\tpass\t1\t0\t0\t-").is_err());
    let records = encode_records(raw, "SERVER", "Test", "run1").unwrap();
    let mut collector = Collector::new(Some(("SERVER".into(), "Test".into(), "run1".into())));
    collector.feed(&format!("noise\n{}\n{}\n", records[0], records[0]));
    let result = collector.finish().unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].result.metrics[0].spikes.len(), 1);
    let wrong_side = encode_records(raw, "CLIENT", "Test", "run1").unwrap();
    let mut collector = Collector::new(Some(("SERVER".into(), "Test".into(), "run1".into())));
    collector.feed(&wrong_side.join("\n"));
    assert!(collector.finish().is_err());
    let mut corrupted = records[0].clone();
    let last = corrupted.pop().unwrap();
    corrupted.push(if last == '0' { '1' } else { '0' });
    let mut collector = Collector::new(None);
    collector.feed(&corrupted);
    assert!(collector.finish().is_err());
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("capture.log");
    fs::write(&log, records.join("\n")).unwrap();
    let root = dir.path();
    let mut args = json!({"path":"capture.log","side":"SERVER","script":"Test","run":"run1"});
    let ok = mcp::call(root, root, "test_decode", args.clone());
    assert_ne!(ok["isError"], true);
    assert_eq!(ok["structuredContent"]["records"][0]["result"]["passed"], 1);
    args["run"] = json!("other");
    let missing = mcp::call(root, root, "test_decode", args);
    assert_eq!(missing["isError"], true);

    let log_path = log.to_str().unwrap();
    let identity = ["--side", "SERVER", "--script", "Test", "--run", "run1"];
    for cmd in [
        vec!["studio", "decode", log_path],
        vec!["profile", "results", log_path],
        vec!["studio", "output", "--input", log_path],
    ] {
        let args = [cmd.as_slice(), &identity].concat();
        assert!(
            !cli(root, &args).status.success(),
            "retired saved-log route: {args:?}"
        );
    }
    let mut args = vec!["profile", "results", log_path];
    args.extend(identity);
    args.extend(["--compare", "run", "candidate"]);
    assert!(!cli(root, &args).status.success());
    let paired = mcp::call(
        root,
        root,
        "test_compare",
        json!({
            "path": "capture.log", "side": "SERVER", "script": "Test", "run": "run1",
            "baseline": "run", "candidate": "candidate",
        }),
    );
    let group = &paired["structuredContent"]["groups"][0];
    assert_eq!(group["base_us"], 7.5, "{paired}");
    assert_eq!(group["candidate_us"], 5.0);
    assert_eq!(group["delta_us"], -2.5);

    let historical = cli(root, &["profile", "results", log_path, "--historical"]);
    assert!(!historical.status.success(), "{}", stdout(&historical));
}

#[test]
fn test_buffers_decode_named_failures_editor_text_and_cases() {
    use rblx_harness::buffer::summary;
    let show = |raw: &str| {
        let mut collector = Collector::new(None);
        collector.feed(
            &encode_records(raw.as_bytes(), "SERVER", "Driver", "run")
                .unwrap()
                .join("\n"),
        );
        summary(&collector.finish().unwrap())
    };
    let digest = "4cfd019a:9";

    // Rows from before the name, draft and case fields read as they did.
    let old = format!("HTB2\nR\tcase\tfail\t1\t2\t0\tFIRST\nF\tDISTANCE\tFIRST\nS\t0\tA/B\t{digest}\n");
    let result = decode(old.as_bytes()).unwrap();
    assert_eq!((result.text.as_str(), result.failures[0].name.as_deref()), ("stored", None));
    assert!(!result.sources[0].draft && result.cases.is_empty());
    assert!(result.sources[0].compile.is_none());
    assert_eq!(
        show(&old),
        "SERVER|Driver|case|fail passed=1 failed=2|FIRST\nFAILED|DISTANCE|FIRST\nFAILED|1 more not listed"
    );

    let new = format!(
        "HTB2\nR\tcase\tfail\t4\t2\t1\tShop adds: Error: no\nF\ttest-1\tError: no\tShop adds\nF\ttest-2\tError: 5\tShop removes\nT\teditor\nC\tjump\tpass\t30.0\t28.4\t240.0\t61.5\t30.0\t2.0\t3\t0\nC\tdash\tunrun\t21.0\t-\t240.0\t-\t30.0\t2.0\t0\t4\nS\t0\tA/B\t{digest}\tdraft\nS\t2\tC\t{digest}\n"
    );
    let result = decode(new.as_bytes()).unwrap();
    assert_eq!(result.text, "editor");
    assert_eq!(result.failures[1].name.as_deref(), Some("Shop removes"));
    assert_eq!((result.sources[0].draft, result.sources[1].draft), (true, false));
    assert_eq!(result.sources[1].instance, "A/C");
    assert_eq!((result.cases[0].worst_rate, result.cases[1].ping_ms), (Some(28.4), None));
    assert_eq!(
        show(&new).lines().skip(1).collect::<Vec<_>>(),
        [
            "TEXT|editor|drafts=1|A/B",
            "FAILED|Shop adds|Error: no",
            "FAILED|Shop removes|Error: 5",
            "CASE|jump|pass|frame_rate=30|worst_second=28.4|target=30|tolerance=2|physics_rate=240|ping=61.5ms|passed=3 failed=0",
            "CASE|dash|unrun|frame_rate=21|target=30|tolerance=2|physics_rate=240|passed=0 failed=4",
        ]
    );
    let read: rblx_harness::buffer::BufferResult =
        serde_json::from_value(json!({"id": "a", "status": "pass", "passed": 1, "failed": 0,
            "skipped": 0, "reason": "-", "metrics": []}))
        .unwrap();
    assert_eq!(read.text, "stored");

    // A source names its directives after its draft mark, and a metric its operations.
    let marked = format!(
        "HTB2\nR\ta\tpass\t1\t0\t0\t-\nT\teditor\nM\trun\tload\tscript\t2\t15\t10\t20\t0\t0\t0\t500\nM\tstep\tload\tscript\t2\t15\t10\t20\t0\t0\t0\nS\t0\tA\t{digest}\to2\nS\t0\tB\t{digest}\tdraft\to-n\nS\t0\tC\t{digest}\to-\nS\t0\tD\t{digest}\tdraft\n"
    );
    let result = decode(marked.as_bytes()).unwrap();
    let read: Vec<_> = result
        .sources
        .iter()
        .map(|s| (s.draft, s.compile.map(|c| (c.optimize, c.native))))
        .collect();
    assert_eq!(
        read,
        [
            (false, Some((Some(2), false))),
            (true, Some((None, true))),
            (false, Some((None, false))),
            (true, None),
        ]
    );
    assert_eq!(
        (result.metrics[0].operations, result.metrics[1].operations),
        (Some(500), None)
    );

    let failures = |count: usize| {
        let rows: String = (1..=count).map(|i| format!("F\ttest-{i}\tno\tname\n")).collect();
        format!("HTB2\nR\tcase\tfail\t0\t{count}\t0\tno\n{rows}")
    };
    assert_eq!(decode(failures(32).as_bytes()).unwrap().failures.len(), 32);
    for bad in [
        failures(33),
        // An unrun or failing case cannot sit in a passing run.
        "HTB2\nR\ta\tpass\t1\t0\t0\t-\nC\tb\tunrun\t-\t-\t-\t-\t-\t-\t0\t0\n".into(),
        "HTB2\nR\ta\tfail\t1\t1\t0\tx\nC\tb\tfail\t-\t-\t-\t-\t-\t-\t1\t0\n".into(),
        "HTB2\nR\ta\tpass\t1\t0\t0\t-\nC\tb\tpass\t-\t-\t-\t-\t30.0\t-\t1\t0\n".into(),
        "HTB2\nR\ta\tpass\t1\t0\t0\t-\nC\tb\tpass\t1.25\t-\t-\t-\t-\t-\t1\t0\n".into(),
        // A draft source needs a run that loaded editor text.
        format!("HTB2\nR\ta\tpass\t1\t0\t0\t-\nS\t0\tA\t{digest}\tdraft\n"),
        "HTB2\nR\ta\tpass\t1\t0\t0\t-\nT\tstored\n".into(),
        format!("HTB2\nR\ta\tpass\t1\t0\t0\t-\nS\t0\tA\t{digest}\to3\n"),
        format!("HTB2\nR\ta\tpass\t1\t0\t0\t-\nS\t0\tA\t{digest}\to2\tdraft\n"),
        "HTB2\nR\ta\tpass\t1\t0\t0\t-\nM\trun\tload\tscript\t1\t5\t5\t8\t0\t0\t0\t0\n".into(),
        "HTB1\nR\ta\tpass\t1\t0\t0\t-\nM\trun\tload\tscript\t1\t5\t5\t8\t0\t0\t0\t9\n".into(),
    ] {
        assert!(decode(bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn plain_transport_is_compact_and_preserves_spaces_at_chunk_edges() {
    use rblx_harness::buffer::summary;
    let mut v1 = String::from("HTB1\nR\tcase\tpass\t1\t0\t0\t-\n");
    for index in 0..32 {
        let method = format!("method{index}{}", "x".repeat(80));
        v1.push_str(&format!(
            "M\t{method}\tload\tscript\t4\t4000\t1000\t500\t4\t0\t10000\n"
        ));
        for sample in 1..=4 {
            v1.push_str(&format!("P\t{method}\tload\tscript\t{sample}\t1000\n"));
        }
    }
    let v2 = v1.replacen("HTB1", "HTB2", 1);
    let old = encode_records(v1.as_bytes(), "SERVER", "Driver", "case").unwrap();
    let new = encode_records(v2.as_bytes(), "SERVER", "Driver", "case").unwrap();
    let bytes = |chunks: &[String]| chunks.iter().map(|line| line.len() + 1).sum::<usize>();
    println!("transport bytes {} -> {}", bytes(&old), bytes(&new));
    assert!(new.len() > 1);
    assert!(bytes(&new) * 100 <= bytes(&old) * 55);
    let mut collector = Collector::new(None);
    for line in new.iter().rev() {
        collector.feed(&format!("12:34:56 {line} - Studio"));
    }
    assert_eq!(collector.finish().unwrap()[0].result.metrics.len(), 32);
    let raw =
        b"HTB2\nR\tcase\tfail\t0\t1\t0\tPERCENT % and a space \nF\tCHECK\tPERCENT % and a space \n";
    let mut collector = Collector::new(None);
    collector.feed(
        &encode_records(raw, "SERVER", "Driver", "fail")
            .unwrap()
            .join("\n"),
    );
    assert_eq!(
        collector.finish().unwrap()[0].result.reason,
        "PERCENT % and a space "
    );

    let raw =
        b"HTB2\nR\tcase\tpass\t1\t0\t0\t-\nM\trun\tload\tscript\t1\t1000\t1000\t2000\t0\t0\t0\n";
    let mut collector = Collector::new(None);
    collector.feed(
        &encode_records(raw, "SERVER", "Driver", "pass")
            .unwrap()
            .join("\n"),
    );
    let report = summary(&collector.finish().unwrap());
    assert_eq!(report.lines().count(), 2);
    assert_eq!(report.matches("SERVER|Driver").count(), 1);
    assert!(!report.contains("=0"));
}

#[cfg(unix)]
#[test]
fn test_decode_checks_freshness_against_studio_digests() {
    use rblx_harness::source_digest::digest;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    let studio = dir.path().join("studio");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&studio).unwrap();
    let spec = "return function() end\n";
    let subject = "return {}\n";
    let raw = format!(
        "HTB1\nR\tjest-1\tpass\t2\t0\t0\t-\nS\tReplicatedStorage/Packages/Signal.spec\t{}\nS\tReplicatedStorage/Packages/Signal\t{}\n",
        digest(spec.as_bytes()),
        digest(subject.as_bytes()),
    );
    let encode = |raw: &str| {
        encode_records(raw.as_bytes(), "SERVER", "JestDriver", "jest-1")
            .unwrap()
            .join("\n")
    };
    fs::write(root.join("jest.log"), encode(&raw)).unwrap();
    let state = studio.join("studio.json");
    let write_state = |subject: &str, console: &str| {
        let value = json!({
            "place_id": 4242,
            "studios": [{"id": "fake", "name": "Fake", "active": true}],
            "console": console,
            "scripts": [
                {"path": "ReplicatedStorage/Packages/Signal.spec", "class": "ModuleScript", "source": spec},
                {"path": "ReplicatedStorage/Packages/Signal", "class": "ModuleScript", "source": subject},
            ],
        });
        fs::write(&state, value.to_string()).unwrap();
    };
    let calls = || -> Vec<String> {
        let value: Value = serde_json::from_str(&fs::read_to_string(&state).unwrap()).unwrap();
        value["calls"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| c.as_str().unwrap().to_string())
            .collect()
    };
    let fake =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/studio_link/fake_studio.py");
    let cmd = format!(
        "/usr/bin/python3 '{}' '{}'",
        fake.display(),
        state.display()
    );
    let launcher = studio.join("studio-mcp");
    fs::write(&launcher, format!("#!/bin/sh\nexec {cmd}\n")).unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let launcher = launcher.to_str().unwrap();
    let envs = [("ROBLOX_STUDIO_MCP", launcher)];
    let args = json!({"path":"jest.log","side":"SERVER","script":"JestDriver","run":"jest-1","studio_id":"fake"});
    let home = dir.path();

    write_state(subject, "");
    let current = mcp::call_env(&root, home, &envs, "test_decode", args.clone());
    assert_ne!(current["isError"], true, "{current}");
    let freshness = &current["structuredContent"]["freshness"];
    assert_eq!(freshness["status"], "current", "{current}");
    assert_eq!(freshness["source"], "studio");
    assert_eq!(freshness["checked"], 2);
    // One digest call; no script text crosses the link.
    assert_eq!(calls(), vec!["read:digests".to_string()]);

    // Without studio_id a run that recorded digests cannot be judged; no file stands in.
    let mut bare_args = args.clone();
    bare_args.as_object_mut().unwrap().remove("studio_id");
    let bare = mcp::call_env(&root, home, &envs, "test_decode", bare_args);
    assert_eq!(bare["isError"], true, "{bare}");
    assert!(bare.to_string().contains("pass studio_id"), "{bare}");

    // A multi_edit in Studio after the run changes the subject: the run is stale.
    let edited = "return {Changed = true}\n";
    write_state(edited, &encode(&raw));
    let stale = mcp::call_env(&root, home, &envs, "test_decode", args.clone());
    assert_eq!(stale["isError"], true, "{stale}");
    let freshness = &stale["structuredContent"]["freshness"];
    assert_eq!(freshness["status"], "stale", "{stale}");
    assert_eq!(freshness["stale"].as_array().unwrap().len(), 1);
    assert_eq!(
        freshness["stale"][0]["instance"],
        "ReplicatedStorage/Packages/Signal"
    );
    assert_eq!(
        freshness["stale"][0]["studio"][0]["digest"],
        digest(edited.as_bytes())
    );

    // The CLI decode of a Studio console reports the same Studio freshness.
    let out = Command::new(env!("CARGO_BIN_EXE_harness"))
        .arg("--root")
        .arg(&root)
        .args(["studio", "output", "--studio-id", "fake", "--mcp-cmd", &cmd])
        .args([
            "--side",
            "SERVER",
            "--script",
            "JestDriver",
            "--run",
            "jest-1",
        ])
        .env("HOME", home)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(
        text.contains("FRESHNESS|stale|source=studio|checked=2"),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "STALE|ReplicatedStorage/Packages/Signal|recorded={}|studio={}",
            digest(subject.as_bytes()),
            digest(edited.as_bytes())
        )),
        "{text}"
    );

    // A recorded path that names no script in Studio is unresolved.
    let moved = format!(
        "HTB1\nR\tjest-1\tpass\t1\t0\t0\t-\nS\tReplicatedStorage/Packages/Gone\t{}\n",
        digest(subject.as_bytes())
    );
    fs::write(root.join("jest.log"), encode(&moved)).unwrap();
    write_state(subject, &encode(&moved));
    let unresolved = mcp::call_env(&root, home, &envs, "test_decode", args.clone());
    assert_ne!(unresolved["isError"], true, "{unresolved}");
    let freshness = &unresolved["structuredContent"]["freshness"];
    assert_eq!(freshness["status"], "unresolved", "{unresolved}");
    assert_eq!(
        freshness["unresolved"][0],
        "ReplicatedStorage/Packages/Gone"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_harness"))
        .arg("--root")
        .arg(&root)
        .args(["studio", "output", "--studio-id", "fake", "--mcp-cmd", &cmd])
        .args([
            "--side",
            "SERVER",
            "--script",
            "JestDriver",
            "--run",
            "jest-1",
        ])
        .env("HOME", home)
        .output()
        .unwrap();
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("UNRESOLVED|ReplicatedStorage/Packages/Gone"),
        "{text}"
    );
}

#[test]
fn test_decode_requires_studio_for_recorded_digests_and_test_compare_marks_control_noise() {
    use rblx_harness::source_digest::digest;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let raw = format!(
        "HTB1\nR\tjest-1\tpass\t2\t0\t0\t-\nS\tReplicatedStorage/Packages/Signal.spec\t{}\nS\tReplicatedStorage/Packages/Signal\t{}\n",
        digest(b"return function() end\n"),
        digest(b"return {}\n"),
    );
    let log = root.join("jest.log");
    let write_log = |raw: &str| {
        let records = encode_records(raw.as_bytes(), "SERVER", "JestDriver", "jest-1").unwrap();
        fs::write(&log, records.join("\n")).unwrap();
    };
    write_log(&raw);
    let args = json!({"path":"jest.log","side":"SERVER","script":"JestDriver","run":"jest-1"});
    let recorded = mcp::call(root, root, "test_decode", args.clone());
    assert_eq!(recorded["isError"], true, "{recorded}");
    assert!(recorded.to_string().contains("pass studio_id"), "{recorded}");

    // A run without digests is reported unrecorded, not current.
    write_log("HTB1\nR\tjest-1\tpass\t1\t0\t0\t-\n");
    let unrecorded = mcp::call(root, root, "test_decode", args.clone());
    assert_ne!(unrecorded["isError"], true);
    assert_eq!(
        unrecorded["structuredContent"]["freshness"]["status"],
        "unrecorded"
    );
    assert!(decode(b"HTB1\nR\tx\tpass\t1\t0\t0\t-\nS\ta\tbad\n").is_err());

    // Controls set the noise band: base 10, controls 9 and 12, so the band is 3 us.
    write_log("HTB1\nR\tbench\tpass\t1\t0\t0\t-\nM\tbase\tload\tscript\t2\t20\t10\t100\t0\t0\t50\nM\tctl1\tload\tscript\t2\t18\t9\t100\t0\t0\t50\nM\tctl2\tload\tscript\t2\t24\t12\t100\t0\t0\t50\nM\tnear\tload\tscript\t2\t22\t11\t100\t0\t0\t50\nM\tfar\tload\tscript\t2\t10\t5\t100\t0\t0\t50\n");
    let compare = |candidate: &str, controls: Value| {
        let mut args = json!({"path":"jest.log","side":"SERVER","script":"JestDriver","run":"jest-1",
            "baseline":"base","candidate":candidate});
        if !controls.is_null() {
            args["controls"] = controls;
        }
        mcp::call(root, root, "test_compare", args)
    };
    let near = compare("near", json!(["ctl1", "ctl2"]));
    let group = &near["structuredContent"]["groups"][0];
    assert_eq!(group["noise_us"], 3.0, "{near}");
    assert_eq!(group["within_noise"], true);
    assert_eq!(near["structuredContent"]["noise"]["status"], "measured");
    let far = compare("far", json!(["ctl1", "ctl2"]));
    assert_eq!(far["structuredContent"]["groups"][0]["within_noise"], false);
    let bare = compare("far", Value::Null);
    assert_eq!(bare["structuredContent"]["groups"][0]["within_noise"], Value::Null);
    assert_eq!(bare["structuredContent"]["noise"]["status"], "unavailable");
    assert_eq!(compare("far", json!(["base"]))["isError"], true);
    assert_eq!(compare("far", json!(["absent"]))["isError"], true);
    // A metric without an operation count, in a log without compile fields, adds neither.
    assert!(bare["structuredContent"].get("notes").is_none(), "{bare}");
    let group = bare["structuredContent"]["groups"][0].as_object().unwrap();
    assert!(!group.keys().any(|k| k.contains("operation")), "{bare}");

    // Nanoseconds per operation are the total time over observations times operations.
    let paired = |side: &str, metrics: &str, sources: &str| {
        let raw = format!("HTB2\nR\tbench\tpass\t1\t0\t0\t-\n{metrics}{sources}");
        let records = encode_records(raw.as_bytes(), side, "LIVE.Bench", "jest-1").unwrap();
        fs::write(&log, records.join("\n")).unwrap();
        mcp::call(root, root, "test_compare", json!({"path":"jest.log","side":side,
            "script":"LIVE.Bench","run":"jest-1","baseline":"base","candidate":"far"}))
    };
    let metric = |method: &str, workload: &str, total: u64, operations: &str| {
        format!("M\t{method}\t{workload}\tscript\t2\t{total}\t{total}\t100\t0\t0\t50{operations}\n")
    };
    let counted = [
        metric("base", "load", 21, "\t3000"),
        metric("far", "load", 9, "\t3000"),
        metric("base", "whole", 21, ""),
        metric("far", "whole", 9, ""),
    ]
    .concat();
    let reply = paired("SERVER", &counted, "");
    let groups = &reply["structuredContent"]["groups"];
    assert_eq!(groups[0]["operations"], 3000, "{reply}");
    assert_eq!(groups[0]["base_ns_per_operation"], 3.5, "{reply}");
    assert_eq!(groups[0]["candidate_ns_per_operation"], 1.5, "{reply}");
    assert_eq!(groups[1]["base_us"], 10.5, "{reply}");
    let whole = groups[1].as_object().unwrap();
    assert!(!whole.keys().any(|k| k.contains("operation")), "{reply}");
    let uneven = metric("base", "load", 21, "\t3000") + &metric("far", "load", 9, "\t1000");
    assert_eq!(paired("SERVER", &uneven, "")["isError"], true);

    // Each note names the timed sources it applies to, with its reason.
    let body = digest(b"return {}\n").replace("fnv1a32:", "");
    let source = |path: &str, mark: &str| format!("S\t0\t{path}\t{body}{mark}\n");
    let shop = "ReplicatedStorage/Shop";
    let server = "ServerScriptService/Shop";
    let driver = "ServerScriptService/Tests/LIVE.Bench";
    let level = "no --!optimize 2";
    let native = "--!native on the client";
    for (side, sources, expected) in [
        ("SERVER", source(shop, "\to2"), vec![]),
        ("SERVER", source(shop, "\to-"), vec![(shop, level)]),
        ("SERVER", source(shop, "\to1"), vec![(shop, level)]),
        ("CLIENT", source(shop, "\to2n"), vec![(shop, native)]),
        ("CLIENT", source(shop, "\to-n"), vec![(shop, level), (shop, native)]),
        ("SERVER", source(shop, "\to2n"), vec![]),
        // Stopped Edit prints CLIENT for code that only servers run.
        ("CLIENT", source(server, "\to2n"), vec![]),
        // The driver is judged only when the run lists no subject.
        ("SERVER", source(shop, "\to2") + &source(driver, "\to-"), vec![]),
        ("SERVER", source(driver, "\to-"), vec![(driver, level)]),
        // A log from before the compile field.
        ("CLIENT", source(shop, ""), vec![]),
    ] {
        let reply = paired(side, &counted, &sources);
        assert_ne!(reply["isError"], true, "{reply}");
        let notes = reply["structuredContent"]["notes"].as_array().cloned().unwrap_or_default();
        assert_eq!(notes.len(), expected.len(), "{side} {sources}: {reply}");
        for (note, (path, why)) in notes.iter().zip(expected) {
            assert!(note.as_str().unwrap().starts_with(&format!("{path}: {why}")), "{note}");
        }
    }
    let many: String = (1..=6).map(|i| source(&format!("ReplicatedStorage/M{i}"), "\to-")).collect();
    let reply = paired("SERVER", &counted, &many);
    let note = reply["structuredContent"]["notes"][0].as_str().unwrap();
    assert!(note.contains("ReplicatedStorage/M4 and 2 more: "), "{note}");
}
