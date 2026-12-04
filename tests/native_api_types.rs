#[path = "support/mcp.rs"]
mod mcp;

use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(home: &Path, root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_harness"))
        .env("HOME", home)
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .expect("launch harness")
}

fn text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("UTF-8 output")
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        text(output),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn api_access_evidence_preserves_restrictions() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cache = home.join(".cache/harness");
    fs::create_dir_all(&cache).unwrap();
    let dump = json!({"Version": 1, "Enums": [], "Classes": [
        {"Name": "Base", "Superclass": "<<<ROOT>>>", "Tags": ["NotCreatable"], "Members": [
            {"Name": "Secret", "MemberType": "Property", "ThreadSafety": "ReadSafe",
             "Security": {"Read": "None", "Write": "PluginSecurity"},
             "Capabilities": {"Read": ["Basic"], "Write": ["StudioPlugin"]}, "Tags": ["ReadOnly"]},
            {"Name": "Unknown", "MemberType": "Property"},
            {"Name": "Locked", "MemberType": "Property", "Security": {"Read": "None", "Write": "None"}, "Tags": ["NotScriptable"]}
        ]},
        {"Name": "Child", "Superclass": "Base", "Members": []}
    ]});
    for args in [
        vec!["api", "access", "Child.Secret"],
        vec![
            "api",
            "batch",
            "inventory",
            "Base",
            "access",
            "Child:Secret",
        ],
    ] {
        let output = run(home, tmp.path(), &args);
        assert_eq!(output.status.code(), Some(2));
        assert!(text(&output).contains("api_access"));
    }
    assert_eq!(
        run(home, tmp.path(), &["api", "describe", "Base.Secret"])
            .status
            .code(),
        Some(2)
    );
    fs::write(cache.join("API-Dump.json"), dump.to_string()).unwrap();
    let batch = run(
        home,
        tmp.path(),
        &["api", "batch", "access", "Child", "inventory", "Base"],
    );
    success(&batch);
    let batch: Value = serde_json::from_slice(&batch.stdout).unwrap();
    assert_eq!(batch["results"][0]["verb"], "access");
    assert_eq!(batch["results"][1]["verb"], "inventory");

    let lookup = |member: &str| {
        let result = mcp::call(
            tmp.path(),
            home,
            "api_access",
            json!({"class_name":"Child", "member":member}),
        );
        assert_ne!(result["isError"], true, "{result}");
        result["structuredContent"]["records"]
            .as_array()
            .unwrap()
            .to_owned()
    };
    let records = lookup("Secret");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["record"], "class-context");
    assert_eq!(records[0]["classes"][1]["name"], "Base");
    let member = &records[1];
    assert_eq!(member["schema"], "roblox-evidence-v1");
    assert_eq!(member["requested_class"], "Child");
    assert_eq!(member["declaring_class"], "Base");
    assert_eq!(member["operations"]["read"]["security"], "None");
    assert_eq!(
        member["operations"]["read"]["contexts"]["game-server"],
        "unknown"
    );
    assert_eq!(member["operations"]["write"]["security"], "PluginSecurity");
    assert_eq!(
        member["operations"]["write"]["capabilities"],
        json!(["StudioPlugin"])
    );
    assert_eq!(
        member["operations"]["write"]["contexts"]["game-client"],
        "denied"
    );
    assert_eq!(
        member["operations"]["write"]["contexts"]["studio-plugin"],
        "unknown"
    );
    assert_eq!(
        member["operations"]["write"]["ordinary_game_denial_basis"],
        json!(["ReadOnly", "requires PluginSecurity"])
    );
    assert_eq!(member["runtime"]["replication"], "unknown");
    assert_eq!(member["documentation"]["status"], "missing");

    let unknown = lookup("Unknown");
    assert_eq!(unknown[1]["operations"]["read"]["security"], "unknown");
    assert_eq!(
        unknown[1]["operations"]["read"]["contexts"]["game-server"],
        "unknown"
    );
    let locked = lookup("Locked");
    assert_eq!(
        locked[1]["operations"]["read"]["contexts"]["game-server"],
        "denied"
    );
    assert_eq!(
        locked[1]["operations"]["read"]["ordinary_game_denial_basis"],
        json!(["NotScriptable"])
    );
    let missing = lookup("Missing");
    assert_eq!(missing[1]["record"], "miss");
}

#[test]
fn types_write_requires_studio_and_has_no_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("project");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&home).unwrap();
    let request = r#"[{"scope":"public","action":"create","owner":"Inventory","type_name":"Item","declaration":"export type Item = { count: number }"}]"#;
    let write = run(&home, &root, &["types", "write", "--request", request]);
    assert_eq!(write.status.code(), Some(2));
    assert_eq!(
        text(&write).trim(),
        "BLOCKED|TYPE8|types write edits Studio scripts; pass --studio-id <id>"
    );
    let cache = run(&home, &root, &["types", "cache", "verify"]);
    assert_ne!(cache.status.code(), Some(0));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert!(!home.join(".cache/harness/type_cache").exists());
}
