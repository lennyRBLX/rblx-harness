//! Studio link reads and batch writes against a fake StudioMCP whose place lives in a state file.
use rblx_harness::source::{Scope, SourceCache};
use rblx_harness::source_digest::digest;
use rblx_harness::studio_link::{
    AttributeValue, BatchEntry, BatchStatus, Create, LinkLimits, SetAttribute, StudioRpc,
};
use serde_json::{json, Value};
use std::{fs, path::Path, time::Duration};

struct Fake {
    _dir: tempfile::TempDir,
    state: std::path::PathBuf,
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
        Self { _dir: dir, state }
    }

    fn rpc(&self, timeout: u64) -> StudioRpc {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/studio_link/fake_studio.py");
        let cmd = format!(
            "/usr/bin/python3 '{}' '{}'",
            script.display(),
            self.state.display()
        );
        let mut rpc = StudioRpc::new(Some(&cmd), timeout).unwrap();
        rpc.set_target("fake");
        rpc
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
}

fn place() -> Value {
    let big: String = (0..40_000)
        .map(|i| format!("local v{i} = \"é\\n\"\n"))
        .collect();
    json!([
        {"path": "ReplicatedStorage/Packages/Big", "class": "ModuleScript", "source": big},
        {"path": "ReplicatedStorage/Packages/Copy", "class": "ModuleScript", "source": "return 1\n"},
        {"path": "ReplicatedStorage/Packages/Same", "class": "ModuleScript", "source": "return 1\n"},
        {"path": "ServerScriptService/Server", "class": "Script", "rc": "Legacy", "source": "print(\"ctl\\u0001\")\r\n"},
        {"path": "StarterPlayer/StarterPlayerScripts/Client", "class": "LocalScript", "rc": "Legacy", "source": ""},
    ])
}

fn small_limits() -> LinkLimits {
    LinkLimits {
        page_bytes: 4096,
        call_bytes: 2048,
        stage_bytes: 700,
    }
}

#[test]
fn read_pages_under_budget_and_reuses_cached_texts() {
    let fake = Fake::new(place(), json!({}));
    let mut rpc = fake.rpc(10);
    rpc.set_limits(small_limits());
    let mut cache = SourceCache::new();
    let set = rpc.read_sources(&Scope::Place, &mut cache).unwrap();
    assert_eq!(set.place_id, 4242);
    assert_eq!(set.entries.len(), 5);
    for (entry, script) in set.entries.iter().zip(place().as_array().unwrap()) {
        assert_eq!(entry.instance_path, script["path"]);
        assert_eq!(entry.text.as_ref(), script["source"].as_str().unwrap());
        assert_eq!(entry.digest, digest(entry.text.as_bytes()));
        assert_eq!(entry.run_context.as_deref(), script["rc"].as_str());
    }
    let state = fake.state();
    let pages = state["text_pages"].as_u64().unwrap();
    assert!(pages > 200, "1 MB in 4 KiB pages took {pages} pages");
    assert!(
        state["read_slots"].as_object().unwrap().is_empty(),
        "slot cleared"
    );

    let scoped = rpc
        .read_sources(
            &Scope::Roots(vec!["ServerScriptService".into()]),
            &mut cache,
        )
        .unwrap();
    assert_eq!(scoped.entries.len(), 1);
    let again = rpc.read_sources(&Scope::Place, &mut cache).unwrap();
    assert_eq!(again, set);
    assert_eq!(
        fake.state()["text_pages"].as_u64().unwrap(),
        pages,
        "cached texts not refetched"
    );
}

#[test]
fn truncated_return_is_a_hard_error() {
    let fake = Fake::new(place(), json!({"cap": 3000}));
    let mut rpc = fake.rpc(10);
    rpc.set_limits(small_limits());
    let error = rpc
        .read_sources(&Scope::Place, &mut SourceCache::new())
        .unwrap_err();
    assert!(
        error.to_string().starts_with("studio-return-truncated"),
        "{error}"
    );
    assert!(
        fake.state()["read_slots"].as_object().unwrap().is_empty(),
        "slot cleared after error"
    );
}

#[test]
fn hung_call_reconnects_and_read_completes() {
    let fake = Fake::new(place(), json!({"flags": ["hang-once"]}));
    let mut rpc = fake.rpc(10);
    rpc.set_timeout(Duration::from_secs(2));
    let set = rpc
        .read_sources(&Scope::Place, &mut SourceCache::new())
        .unwrap();
    assert_eq!(set.entries.len(), 5);
    assert_eq!(fake.state()["hung"], true);
}

fn update(fake: &Fake, path: &str, text: &str) -> BatchEntry {
    BatchEntry {
        instance_path: path.into(),
        expected_digest: Some(digest(fake.source(path).unwrap().as_bytes())),
        new_text: text.into(),
        create: None,
    }
}

#[test]
fn digest_mismatch_refuses_the_whole_batch() {
    let fake = Fake::new(place(), json!({}));
    let mut rpc = fake.rpc(10);
    let good = update(&fake, "ReplicatedStorage/Packages/Copy", "return 2\n");
    let mut stale = update(&fake, "ServerScriptService/Server", "print(1)\n");
    stale.expected_digest = Some(digest(b"older text"));
    let result = rpc.apply_batch(&[good, stale]).unwrap();
    assert_eq!(result.status, BatchStatus::Refused);
    assert_eq!(result.entries[0].status, "ready");
    assert_eq!(result.entries[1].status, "digest-mismatch");
    assert_eq!(
        fake.source("ReplicatedStorage/Packages/Copy").unwrap(),
        "return 1\n"
    );
}

#[test]
fn commit_writes_creates_and_stages_large_text() {
    let fake = Fake::new(place(), json!({}));
    let mut rpc = fake.rpc(10);
    rpc.set_limits(small_limits());
    let large: String = "-- é\n".repeat(900);
    let batch = [
        update(&fake, "ReplicatedStorage/Packages/Copy", &large),
        BatchEntry {
            instance_path: "ServerScriptService/New".into(),
            expected_digest: None,
            new_text: "return {}\n".into(),
            create: Some(Create {
                class_name: "ModuleScript".into(),
                parent: "ServerScriptService".into(),
            }),
        },
    ];
    let result = rpc.apply_batch(&batch).unwrap();
    assert_eq!(result.status, BatchStatus::Committed, "{result:?}");
    assert_eq!(
        result.entries[0].digest.as_deref(),
        Some(digest(large.as_bytes()).as_str())
    );
    assert_eq!(result.entries[1].status, "created");
    assert_eq!(
        fake.source("ReplicatedStorage/Packages/Copy").unwrap(),
        large
    );
    let state = fake.state();
    assert!(state["stage_calls"].as_u64().unwrap() >= 7);
    assert!(
        state["max_code"].as_u64().unwrap() < 2048 + 16_000,
        "staged calls stay small"
    );
    assert!(state["write_slots"].as_object().unwrap().is_empty());
    assert!(
        state["calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| *c == "commit:commit")
            .count()
            == 1
    );
}

#[test]
fn failed_write_reports_rollback() {
    for (extra, status, restored) in [
        (
            json!({"fail_write": 1}),
            BatchStatus::RolledBack,
            "restored",
        ),
        (
            json!({"fail_write": 1, "fail_restore": true}),
            BatchStatus::RollbackFailed,
            "restore-failed",
        ),
    ] {
        let fake = Fake::new(place(), extra);
        let mut rpc = fake.rpc(10);
        let batch = [
            update(&fake, "ReplicatedStorage/Packages/Copy", "return 2\n"),
            update(&fake, "ServerScriptService/Server", "print(2)\n"),
        ];
        let result = rpc.apply_batch(&batch).unwrap();
        assert_eq!(result.status, status);
        assert!(result.reason.unwrap().contains("forced failure"));
        assert_eq!(result.entries[0].status, restored);
        assert_eq!(result.entries[1].status, "untouched");
        let copy = fake.source("ReplicatedStorage/Packages/Copy").unwrap();
        assert_eq!(copy == "return 1\n", status == BatchStatus::RolledBack);
        assert_eq!(
            result.entries[0].digest.as_deref(),
            Some(digest(copy.as_bytes()).as_str())
        );
    }
}

#[test]
fn luau_programs_page_commit_and_roll_back_under_lute() {
    let lute = rblx_harness::gates::bundled_tool("lute");
    if !lute.is_file() {
        println!("UNRUN|studio link Luau requires tools/bin/lute");
        return;
    }
    let wrap = |name: &str, program: &str| {
        format!(
            "local function {name}(RequestJson)\n{}\n{program}\nend",
            include_str!("../src/studio_link/common.luau")
        )
    };
    let driver = include_str!("fixtures/studio_link/lute_driver.luau")
        .replace(
            "--@PROGRAM_READ",
            &wrap("readProgram", include_str!("../src/studio_link/read.luau")),
        )
        .replace(
            "--@PROGRAM_COMMIT",
            &wrap(
                "commitProgram",
                include_str!("../src/studio_link/commit.luau"),
            ),
        )
        .replace(
            "--@PROGRAM_PROBE",
            &wrap("probeProgram", include_str!("../src/studio_link/probe.luau")),
        )
        .replace(
            "--@PROGRAM_PACKAGES",
            &wrap(
                "packagesProgram",
                include_str!("../src/studio_link/packages.luau"),
            ),
        )
        .replace(
            "--@PROGRAM_DRAFTS",
            &wrap("draftsProgram", include_str!("../src/offline/drafts.luau")),
        )
        .replace("DIGEST_EMPTY", &format!("\"{}\"", digest(b"")))
        .replace("DIGEST_PRINT2", &format!("\"{}\"", digest(b"print(2)\n")));
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("driver.luau");
    fs::write(&script, driver).unwrap();
    let out = std::process::Command::new(lute)
        .arg("run")
        .arg(&script)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    let big: String = (1..=3000)
        .map(|i| format!("local v{i} = \"é\\t\u{1}\"\r\n"))
        .collect();
    for line in [
        format!("READ_OK"),
        format!("\t{}", digest(big.as_bytes())),
        "SCOPED_OK".into(),
        "EDITOR_OK".into(),
        "DIGESTS_OK".into(),
        "REFUSED_OK".into(),
        "ROLLBACK_OK".into(),
        format!("COMMIT_OK\t{}", digest(b"print(2)\n")),
        "FOLDER_OK".into(),
        "PROBE_OK".into(),
        format!(
            "PACKAGES_OK\t{}",
            rblx_harness::studio_link::content_digest(&[
                ("ReplicatedStorage/Shared/X".into(), digest(b"return 1\n")),
                ("ReplicatedStorage/Shared/Round".into(), digest(b"return 3\n")),
                ("ReplicatedStorage/Shared/Sub/Y".into(), digest(b"return 2\n")),
            ])
        ),
        format!(
            "DRAFTS_OK\t{}\t{}",
            digest(b"one\ntwo\nthree\n"),
            digest(b"one\ntwo \"2\"\nthree\nfour\n")
        ),
    ] {
        assert!(text.contains(&line), "missing {line:?} in {text}");
    }
}

#[test]
fn digest_reads_list_every_same_named_script_in_one_call() {
    let fake = Fake::new(
        json!([
            {"path": "ReplicatedStorage/Twin", "class": "ModuleScript", "source": "return 1\n"},
            {"path": "ReplicatedStorage/Twin", "class": "ModuleScript", "source": "return 2\n"},
            {"path": "ServerScriptService/Server", "class": "Script", "source": "print(1)\n"},
        ]),
        json!({}),
    );
    let mut rpc = fake.rpc(10);
    let paths: Vec<String> = [
        "ReplicatedStorage/Twin",
        "ServerScriptService/Server",
        "Gone",
    ]
    .iter()
    .map(|p| p.to_string())
    .collect();
    let found = rpc.read_digests(&paths).unwrap();
    assert_eq!(
        found["ReplicatedStorage/Twin"],
        vec![digest(b"return 1\n"), digest(b"return 2\n")]
    );
    assert_eq!(
        found["ServerScriptService/Server"],
        vec![digest(b"print(1)\n")]
    );
    assert!(found["Gone"].is_empty());
    assert_eq!(fake.state()["calls"], json!(["read:digests"]));

    let recorded = vec![
        ("ReplicatedStorage/Twin".to_string(), digest(b"return 2\n")),
        (
            "ServerScriptService/Server".to_string(),
            digest(b"print(1)\n"),
        ),
    ];
    let report = rblx_harness::source_digest::studio_freshness(&mut rpc, &recorded).unwrap();
    assert_eq!(report["status"], "current", "{report}");
    assert_eq!(report["source"], "studio");
}

fn create(path: &str, class: &str, text: &str) -> BatchEntry {
    let (parent, _) = path.rsplit_once('/').unwrap();
    BatchEntry {
        instance_path: path.into(),
        expected_digest: None,
        new_text: text.into(),
        create: Some(Create {
            class_name: class.into(),
            parent: parent.into(),
        }),
    }
}

#[test]
fn folder_and_script_creates_roll_back_atomically() {
    let stamp = |path: &str| SetAttribute {
        instance_path: path.into(),
        name: "HarnessManaged".into(),
        value: AttributeValue::Bool(true),
    };
    let batch = [
        create("ServerScriptService/Tests", "Folder", ""),
        create("ServerScriptService/Tests/Fix.Shop", "Script", "print(1)\n"),
    ];
    let attributes = [stamp("ServerScriptService/Tests")];
    for fail in [1, 2] {
        let fake = Fake::new(place(), json!({"fail_write": fail}));
        let mut rpc = fake.rpc(10);
        let result = rpc.apply_batch_with_attributes(&batch, &attributes).unwrap();
        assert_eq!(result.status, BatchStatus::RolledBack, "{result:?}");
        let state = fake.state();
        assert!(state["instances"].as_array().unwrap().is_empty(), "folder gone after fail at {fail}");
        assert!(fake.source("ServerScriptService/Tests/Fix.Shop").is_none());
        assert_eq!(result.entries.len(), 3);
        assert_eq!(result.entries[0].status, "restored");
    }

    let fake = Fake::new(place(), json!({}));
    let mut rpc = fake.rpc(10);
    let result = rpc.apply_batch_with_attributes(&batch, &attributes).unwrap();
    assert_eq!(result.status, BatchStatus::Committed, "{result:?}");
    assert_eq!(result.entries[0].digest, None);
    assert_eq!(result.entries[2].status, "attribute-set");
    let folder = fake.state()["instances"][0].clone();
    assert_eq!(folder["path"], "ServerScriptService/Tests");
    assert_eq!(folder["attributes"]["HarnessManaged"], true);
    assert_eq!(
        fake.source("ServerScriptService/Tests/Fix.Shop").unwrap(),
        "print(1)\n"
    );
    let probe = rpc
        .probe_instances(&["ServerScriptService/Tests".into(), "ServerScriptService/None".into()])
        .unwrap();
    assert_eq!(probe.place_id, 4242);
    assert_eq!(probe.entries[0].class_name.as_deref(), Some("Folder"));
    assert_eq!(probe.entries[0].attributes["HarnessManaged"], json!(true));
    assert_eq!(probe.entries[1].status, "missing");

    let again = rpc.apply_batch(&batch[..1]).unwrap();
    assert_eq!(again.status, BatchStatus::Refused);
    assert_eq!(again.entries[0].status, "exists");

    let reversed = [batch[1].clone(), batch[0].clone()];
    let error = rpc.apply_batch(&reversed).err().unwrap().to_string();
    assert!(error.contains("comes before its parent"), "{error}");
    let texted = [create("ServerScriptService/Other", "Folder", "x")];
    assert!(rpc.apply_batch(&texted).is_err());
}
