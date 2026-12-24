//! Studio targets of the harness writers against the fake StudioMCP: one batch per write, digest
//! checks, rollback on a forced mid-batch failure, and no file written anywhere.
use rblx_harness::source::{Scope, SourceCache};
use rblx_harness::source_digest::digest;
use rblx_harness::studio_link::{BatchStatus, StudioRpc};
use rblx_harness::studio_write::{
    apply_workspace_edit, workspace_edit_documents, PositionEncoding,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const SERVICE: &str = "local m = {}\n\nfunction m:Start() end\n\nreturn m\n";
const TYPES: &str = "export type Old = { n: number }\n\nreturn {}\n";

struct Fake {
    _dir: tempfile::TempDir,
    state: PathBuf,
    /// Project root, HOME and TMPDIR of every harness run; each must stay empty.
    project: tempfile::TempDir,
    home: tempfile::TempDir,
    tmp: tempfile::TempDir,
}

impl Fake {
    fn new(scripts: Value, extra: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("studio.json");
        let mut value = json!({"place_id": 4242, "scripts": scripts});
        for (k, v) in extra.as_object().unwrap() {
            value[k] = v.clone();
        }
        fs::write(&state, value.to_string()).unwrap();
        Self {
            _dir: dir,
            state,
            project: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
            tmp: tempfile::tempdir().unwrap(),
        }
    }

    fn cmd(&self) -> String {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/studio_link/fake_studio.py");
        format!(
            "/usr/bin/python3 '{}' '{}'",
            script.display(),
            self.state.display()
        )
    }

    fn rpc(&self) -> StudioRpc {
        let mut rpc = StudioRpc::new(Some(&self.cmd()), 10).unwrap();
        rpc.set_target("fake");
        rpc
    }

    fn harness(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_harness"))
            .arg("--root")
            .arg(self.project.path())
            .args(args)
            .args(["--studio-id", "fake", "--mcp-cmd", &self.cmd()])
            .env("HOME", self.home.path())
            .env("TMPDIR", self.tmp.path())
            .env_remove("XDG_CACHE_HOME")
            .output()
            .unwrap()
    }

    fn state(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    fn source(&self, path: &str) -> Option<String> {
        self.state()["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["path"] == path)
            .map(|s| s["source"].as_str().unwrap().to_string())
    }

    fn commits(&self) -> usize {
        self.state()["calls"]
            .as_array()
            .map(|calls| calls.iter().filter(|c| *c == "commit:commit").count())
            .unwrap_or(0)
    }

    fn assert_no_files(&self) {
        for dir in [self.project.path(), self.home.path(), self.tmp.path()] {
            let left: Vec<_> = walkdir::WalkDir::new(dir)
                .min_depth(1)
                .into_iter()
                .flatten()
                .map(|e| e.path().display().to_string())
                .collect();
            assert!(left.is_empty(), "files written: {left:?}");
        }
    }
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn lute_present() -> bool {
    rblx_harness::gates::bundled_tool("lute").is_file()
}

fn place() -> Value {
    json!([
        {"path": "ReplicatedStorage/Types/Inventory", "class": "ModuleScript", "source": TYPES},
        {"path": "ServerScriptService/Services/Inventory", "class": "ModuleScript", "source": SERVICE},
        {"path": "ServerScriptService/Services/PlayerData", "class": "ModuleScript", "source": "return {}\n"},
        {"path": "ServerScriptService/Server", "class": "Script", "rc": "Legacy", "source": "print(1)\n"},
    ])
}

fn type_ops() -> Value {
    json!({"operations": [
        {"scope": "public", "action": "create", "owner": "Inventory", "type_name": "Item",
         "declaration": "export type Item = { count: number }"},
        {"scope": "service", "action": "create", "owner": "Inventory", "type_name": "Slot",
         "declaration": "type Slot = { item: string }"},
        {"scope": "public", "action": "create", "owner": "Shop", "type_name": "Offer",
         "declaration": "export type Offer = { price: number }"},
    ]})
}

#[test]
fn types_write_plans_one_digest_checked_batch() {
    let fake = Fake::new(place(), json!({}));
    let mut rpc = fake.rpc();
    let set = rpc
        .read_sources(
            &Scope::Roots(vec![
                "ReplicatedStorage".into(),
                "ServerScriptService".into(),
            ]),
            &mut SourceCache::new(),
        )
        .unwrap();
    let ops = type_ops()["operations"].as_array().unwrap().clone();
    let (outcomes, batch) = rblx_harness::types::plan_types_studio(&set, &ops, None).unwrap();
    let paths: Vec<&str> = batch.iter().map(|e| e.instance_path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "ReplicatedStorage/Types/Inventory",
            "ReplicatedStorage/Types/Shop",
            "ServerScriptService/Services/Inventory",
        ]
    );
    assert_eq!(
        batch[0].expected_digest.as_deref(),
        Some(digest(TYPES.as_bytes()).as_str())
    );
    assert_eq!(
        batch[0].new_text,
        "export type Old = { n: number }\n\nexport type Item = { count: number }\n\nreturn {}\n"
    );
    let create = batch[1].create.as_ref().unwrap();
    assert_eq!(
        (create.class_name.as_str(), create.parent.as_str()),
        ("ModuleScript", "ReplicatedStorage/Types")
    );
    assert!(batch[1].expected_digest.is_none());
    assert_eq!(
        batch[1].new_text,
        "export type Offer = { price: number }\n\nreturn {}\n"
    );
    assert_eq!(
        batch[2].new_text,
        "local m = {}\n\nfunction m:Start() end\n\ntype Slot = { item: string }\n\nreturn m\n"
    );
    let names: Vec<&str> = outcomes
        .iter()
        .map(|o| o["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Inventory.Item", "Inventory.Slot", "Shop.Offer"]);

    let missing = [
        json!({"scope": "service", "action": "create", "owner": "Nope",
        "type_name": "T", "declaration": "type T = number"}),
    ];
    let error = rblx_harness::types::plan_types_studio(&set, &missing, None)
        .err()
        .unwrap();
    assert!(
        error.to_string().contains("service Nope does not exist"),
        "{error}"
    );
}

#[test]
fn types_write_commits_once_and_writes_no_file() {
    let fake = Fake::new(place(), json!({}));
    let request = type_ops().to_string();
    let out = fake.harness(&["types", "write", "--request", &request]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(
        text(&out).starts_with("OK\n1|created|Inventory.Item"),
        "{}",
        text(&out)
    );
    assert_eq!(fake.commits(), 1);
    assert!(fake
        .source("ReplicatedStorage/Types/Inventory")
        .unwrap()
        .contains("export type Item = { count: number }"));
    assert_eq!(
        fake.source("ReplicatedStorage/Types/Shop").unwrap(),
        "export type Offer = { price: number }\n\nreturn {}\n"
    );
    assert!(fake
        .source("ServerScriptService/Services/Inventory")
        .unwrap()
        .contains("type Slot = { item: string }"));
    fake.assert_no_files();

    // A repeat is refused by the writer before any commit.
    let again = fake.harness(&["types", "write", "--request", &request]);
    assert_eq!(again.status.code(), Some(2), "{}", text(&again));
    assert!(text(&again).contains("BLOCKED|TYPE8|operation 1|Item already exists"));
    assert_eq!(fake.commits(), 1);
    fake.assert_no_files();
}

#[test]
fn forced_mid_batch_failure_leaves_every_script_unchanged() {
    let fake = Fake::new(place(), json!({"fail_write": 2}));
    let before = fake.state()["scripts"].clone();
    let out = fake.harness(&["types", "write", "--request", &type_ops().to_string()]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out));
    assert!(
        text(&out).contains("studio-write-rolled-back"),
        "{}",
        text(&out)
    );
    assert_eq!(fake.commits(), 1);
    assert_eq!(fake.state()["scripts"], before, "every script restored");
    assert!(fake.source("ReplicatedStorage/Types/Shop").is_none());
    fake.assert_no_files();

    // The same holds for workspace edits.
    let mut rpc = fake.rpc();
    let set = rpc
        .read_sources(&Scope::Place, &mut SourceCache::new())
        .unwrap();
    let rename = |line: u32, from: u32, to: u32| {
        json!({"range": {"start": {"line": line, "character": from},
                         "end": {"line": line, "character": to}}, "newText": "z"})
    };
    let edit = json!({"changes": {
        "studio/ServerScriptService/Server.luau": [rename(0, 6, 7)],
        "studio/ServerScriptService/Services/Inventory.luau": [rename(0, 6, 7)],
    }});
    let docs = workspace_edit_documents(&edit, |uri| {
        uri.strip_prefix("studio/")
            .and_then(|p| p.strip_suffix(".luau"))
            .map(str::to_string)
    })
    .unwrap();
    let batch = apply_workspace_edit(&set, &docs, PositionEncoding::Utf16).unwrap();
    assert_eq!(batch.len(), 2);
    let result = rpc.apply_batch(&batch).unwrap();
    assert_eq!(result.status, BatchStatus::Committed);
    assert_eq!(
        fake.source("ServerScriptService/Server").unwrap(),
        "print(z)\n"
    );
    assert_eq!(
        fake.source("ServerScriptService/Services/Inventory")
            .unwrap(),
        SERVICE.replacen("m", "z", 1)
    );
}

#[test]
fn stale_digest_refuses_a_workspace_edit() {
    let fake = Fake::new(place(), json!({}));
    let mut rpc = fake.rpc();
    let set = rpc
        .read_sources(&Scope::Place, &mut SourceCache::new())
        .unwrap();
    let mut state = fake.state();
    state["scripts"][3]["source"] = json!("print(2)\n");
    fs::write(&fake.state, state.to_string()).unwrap();
    let edit = json!({"changes": {"ServerScriptService/Server": [
        {"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
         "newText": "--x\n"}
    ]}});
    let docs = workspace_edit_documents(&edit, |uri| Some(uri.to_string())).unwrap();
    let batch = apply_workspace_edit(&set, &docs, PositionEncoding::Utf16).unwrap();
    let error = rblx_harness::studio_write::commit(&mut rpc, &batch).unwrap_err();
    assert!(error.to_string().contains("digest-mismatch"), "{error}");
    assert_eq!(
        fake.source("ServerScriptService/Server").unwrap(),
        "print(2)\n"
    );
}

#[test]
fn data_write_commits_the_pair_in_one_batch_without_files() {
    if !lute_present() {
        println!("UNRUN|studio data-write requires tools/bin/lute");
        return;
    }
    let fake = Fake::new(place(), json!({}));
    let out = fake.harness(&[
        "data-write",
        "Coins.Amount",
        "--default",
        "0",
        "--dev",
        "100",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(
        text(&out)
            .starts_with("data_write: WRITTEN\n\nServerScriptService/Services/PlayerData/Default:"),
        "{}",
        text(&out)
    );
    assert_eq!(fake.commits(), 1);
    let default = fake
        .source("ServerScriptService/Services/PlayerData/Default")
        .unwrap();
    assert!(default.contains("export type Coins = {"), "{default}");
    assert!(default.contains("Amount = 0"), "{default}");
    let dev = fake
        .source("ServerScriptService/Services/PlayerData/Development")
        .unwrap();
    assert!(dev.contains("Amount = 100"), "{dev}");
    assert!(fake
        .source("ServerScriptService/Services/PlayerData/Typed")
        .unwrap()
        .contains("function m.Coins(player: Player)"));
    fake.assert_no_files();

    // An update runs the shape diff against the Studio default and commits once more.
    let out = fake.harness(&[
        "data-write",
        "Coins.Amount",
        "--default",
        "5",
        "--dev",
        "50",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert_eq!(fake.commits(), 2);
    assert!(fake
        .source("ServerScriptService/Services/PlayerData/Default")
        .unwrap()
        .contains("Amount = 5"));
    let calls = fake.state()["calls"].clone();

    // A refused literal commits nothing.
    let out = fake.harness(&[
        "data-write",
        "Coins.Amount",
        "--default",
        "foo()",
        "--dev",
        "1",
    ]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("data_write: REFUSED"), "{}", text(&out));
    assert!(text(&out).contains("DATA4"), "{}", text(&out));
    assert_eq!(fake.commits(), 2);
    assert!(fake.state()["calls"].as_array().unwrap().len() > calls.as_array().unwrap().len());
    fake.assert_no_files();
}

#[test]
fn types_write_data_operation_stages_player_data() {
    if !lute_present() {
        println!("UNRUN|studio types data operations require tools/bin/lute");
        return;
    }
    let fake = Fake::new(place(), json!({}));
    let request = json!({"operations": [
        {"scope": "public", "action": "create", "owner": "Inventory", "type_name": "Item",
         "declaration": "export type Item = { count: number }"},
        {"scope": "data", "action": "create", "owner": "Inventory", "field_path": "Capacity",
         "default_value": "20", "development_value": "100"},
    ]})
    .to_string();
    let out = fake.harness(&["types", "write", "--request", &request]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(
        text(&out).contains("2|created|PlayerData.Inventory"),
        "{}",
        text(&out)
    );
    assert_eq!(fake.commits(), 1);
    assert!(fake
        .source("ServerScriptService/Services/PlayerData/Default")
        .unwrap()
        .contains("Capacity = 20"));
    assert!(fake
        .source("ReplicatedStorage/Types/Inventory")
        .unwrap()
        .contains("export type Item"));
    fake.assert_no_files();
}

#[test]
fn data_writes_use_the_manifest_player_data_path() {
    if !lute_present() {
        println!("UNRUN|studio data-write requires tools/bin/lute");
        return;
    }
    let mut scripts = place();
    let list = scripts.as_array_mut().unwrap();
    list.retain(|s| s["path"] != "ServerScriptService/Services/PlayerData");
    list.push(json!({"path": "ServerStorage/Game/PlayerData", "class": "ModuleScript",
        "source": "return {}\n"}));
    let fake = Fake::new(scripts, json!({}));
    let write = ["data-write", "Coins.Amount", "--default", "0", "--dev", "100"];
    let refused = |cause: &str| {
        let out = fake.harness(&write);
        assert_eq!(out.status.code(), Some(2), "{}", text(&out));
        assert!(text(&out).contains(cause), "{}", text(&out));
        assert_eq!(fake.commits(), 0);
    };
    let manifest = |path: Value| {
        let body = json!({"schema": 1, "player_data": path}).to_string();
        fs::write(fake.project.path().join("manifest.json"), body).unwrap()
    };
    // Each refusal names the path it looked at or what is wrong with the manifest entry.
    refused("no PlayerData module at ServerScriptService/Services/PlayerData");
    manifest(json!("ServerStorage/Data"));
    refused("no PlayerData module at ServerStorage/Data");
    manifest(json!(7));
    refused("player_data must be an instance path");

    manifest(json!("ServerStorage.Game.PlayerData"));
    let out = fake.harness(&write);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    assert!(text(&out).contains("ServerStorage/Game/PlayerData/Default:"), "{}", text(&out));
    let default = fake.source("ServerStorage/Game/PlayerData/Default").unwrap();
    assert!(default.contains("Amount = 0"), "{default}");
    assert!(fake.source("ServerStorage/Game/PlayerData/Typed").is_some());

    // The data scope of `types write` uses the same module.
    let request = json!({"operations": [{"scope": "data", "action": "create", "owner": "Coins",
        "field_path": "Bonus", "default_value": "5", "development_value": "6"}]})
    .to_string();
    let out = fake.harness(&["types", "write", "--request", &request]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    let default = fake.source("ServerStorage/Game/PlayerData/Default").unwrap();
    assert!(default.contains("Bonus = 5"), "{default}");
    assert!(fake.source("ServerScriptService/Services/PlayerData/Default").is_none());
}
