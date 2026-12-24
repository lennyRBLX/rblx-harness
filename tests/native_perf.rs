use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path, process::Command};

#[derive(Deserialize)]
struct Fixtures {
    cases: Vec<Fixture>,
}

#[derive(Deserialize)]
struct Fixture {
    name: String,
    rules: BTreeSet<String>,
    source: String,
}

#[test]
fn performance_audit_checks_microprofiler_capture_lifecycle() {
    if !Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tools/bin/lute")
        .is_file()
    {
        println!("UNRUN|performance rule cases require tools/bin/lute");
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("project");
    let home = temp.path().join("home");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&home).unwrap();
    let fixtures: Fixtures =
        toml::from_str(include_str!("fixtures/microprofiler-audit.toml")).unwrap();
    let paths = fixtures
        .cases
        .iter()
        .map(|case| format!("ReplicatedStorage/{}", case.name))
        .collect::<Vec<_>>();
    let mut scripts: Vec<_> = fixtures
        .cases
        .iter()
        .zip(&paths)
        .map(|(case, path)| json!({"path": path, "class": "ModuleScript", "source": case.source}))
        .collect();
    let lookup = "ReplicatedStorage/Lookup";
    let broken = "ReplicatedStorage/Broken";
    for (path, source) in [
        (lookup, "return table.find({1, 2}, 2)\n"),
        (broken, "local unfinished =\n"),
    ] {
        scripts.push(json!({"path": path, "class": "ModuleScript", "source": source}));
    }
    let state = temp.path().join("studio.json");
    fs::write(
        &state,
        json!({"place_id": 4242, "scripts": scripts}).to_string(),
    )
    .unwrap();
    let studio = format!(
        "/usr/bin/python3 '{}' '{}'",
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/guards/fake_studio.py")
            .display(),
        state.display()
    );
    let check = |paths: &[&str]| -> Value {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command
            .arg("--root")
            .arg(&root)
            .args(["check", "studio", "--only", "performance", "--json"])
            .args(["--studio-id", "fake", "--mcp-cmd", &studio])
            .env("HOME", &home)
            .env("RBLX_HARNESS_TESTING", "1");
        for path in paths {
            command.args(["--path", path]);
        }
        let out = command.output().unwrap();
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
    };
    let mut named: Vec<&str> = paths.iter().map(String::as_str).collect();
    named.push(lookup);
    let report = check(&named);
    assert_eq!(report["blocked"], true, "{report}");
    assert_eq!(report["rules"][0]["family"], "performance", "{report}");
    let findings = report["rules"][0]["findings"].as_array().unwrap();
    for (case, path) in fixtures.cases.iter().zip(&paths) {
        let mut observed = BTreeSet::new();
        for finding in findings
            .iter()
            .filter(|finding| finding["instance_path"] == *path)
        {
            let id = finding["id"].as_str().unwrap();
            let error = match id {
                "OPT24" | "OPT25" => true,
                "OPT26" => false,
                "GATE4" => panic!("{}: {finding}", case.name),
                _ => continue,
            };
            assert_eq!(finding["error"], error, "{finding}");
            observed.insert(id.to_owned());
        }
        assert_eq!(observed, case.rules, "{}: {report}", case.name);
    }
    let found = |id: &str| {
        findings
            .iter()
            .find(|f| f["instance_path"] == lookup && f["id"] == id)
    };
    assert_eq!(
        found("OPT21").map(|f| &f["error"]),
        Some(&json!(false)),
        "{report}"
    );
    // A script the checker cannot parse blocks instead of reading clear.
    let report = check(&[broken]);
    assert_eq!(report["blocked"], true, "{report}");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}
