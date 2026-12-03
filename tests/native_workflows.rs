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
    assert!(errors.iter().any(|e| e.contains("legacy plugin asset")));
    assert!(errors.iter().any(|e| e.contains("unknown assets")));
    assert!(errors.iter().any(|e| e.contains("project Main")));
    let boot = cli(root, &["studio", "boot"]);
    assert_eq!(boot.status.code(), Some(3));
    let verdict = response(&boot);
    assert_eq!(verdict["pass"], false);
    assert_eq!(verdict["environment"]["cause"], "no-project");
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
    let long_line = "a".repeat(12_001);
    fs::write(
        root.join("source.luau"),
        format!("one\n{long_line}\nthree\n"),
    )
    .unwrap();
    let bounded = mcp::call(
        root,
        root,
        "source_read",
        json!({"path":"source.luau","first":2,"last":2}),
    );
    assert_ne!(bounded["isError"], true);
    let pack = &bounded["structuredContent"];
    assert_eq!(pack["preview_complete"], false);
    assert_eq!(pack["items"][0]["text"], "a".repeat(12_000));
    assert_eq!(pack["items"][0]["omitted_chars"], 2);
    let outside = mcp::call(root, root, "source_read", json!({"path":"../outside"}));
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

    fs::write(
        &log,
        r#"{"status":"pass","passed":1,"failed":0,"skipped":0}"#,
    )
    .unwrap();
    let historical = cli(root, &["profile", "results", log_path, "--historical"]);
    assert!(historical.status.success(), "{}", stdout(&historical));
    assert_eq!(
        stdout(&historical).trim(),
        "HISTORICAL|legacy-status=pass|passed=1 failed=0 skipped=0"
    );
}

#[test]
fn test_decode_reports_stale_sources_and_test_compare_marks_control_noise() {
    use rblx_harness::source_digest::digest;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("shared/src/ReplicatedStorage/Packages")).unwrap();
    fs::write(
        root.join("Main.project.json"),
        r#"{"name":"Main","tree":{"$className":"DataModel","ReplicatedStorage":{"$path":"shared/src/ReplicatedStorage"}}}"#,
    )
    .unwrap();
    let spec = root.join("shared/src/ReplicatedStorage/Packages/Signal.spec.luau");
    let subject = root.join("shared/src/ReplicatedStorage/Packages/Signal.luau");
    fs::write(&spec, "return function() end\r\n").unwrap();
    fs::write(&subject, "return {}\n").unwrap();
    // Studio holds LF text; the recorded digest must match the CRLF file on disk.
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
    let current = mcp::call(root, root, "test_decode", args.clone());
    assert_ne!(current["isError"], true, "{current}");
    let freshness = &current["structuredContent"]["freshness"];
    assert_eq!(freshness["status"], "current", "{current}");
    assert_eq!(freshness["checked"], 2);

    // A subject edited after the run makes the run stale.
    fs::write(&subject, "return {Changed = true}\n").unwrap();
    let stale = mcp::call(root, root, "test_decode", args.clone());
    assert_eq!(stale["isError"], true, "{stale}");
    let freshness = &stale["structuredContent"]["freshness"];
    assert_eq!(freshness["status"], "stale");
    assert_eq!(
        freshness["stale"][0]["instance"],
        "ReplicatedStorage/Packages/Signal"
    );
    assert_eq!(
        freshness["stale"][0]["disk"][0]["path"],
        "shared/src/ReplicatedStorage/Packages/Signal.luau"
    );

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
}
