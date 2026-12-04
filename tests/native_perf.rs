#[path = "support/mcp.rs"]
mod mcp;

use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeSet, fs, path::Path};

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
    let scripts: Vec<_> = fixtures
        .cases
        .iter()
        .zip(&paths)
        .map(|(case, path)| json!({"path": path, "class": "ModuleScript", "source": case.source}))
        .collect();
    let state = temp.path().join("studio.json");
    fs::write(&state, json!({"place_id": 4242, "scripts": scripts}).to_string()).unwrap();
    let launcher = temp.path().join("studio-mcp");
    fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nexec /usr/bin/python3 '{}' '{}'\n",
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/studio_link/fake_studio.py")
                .display(),
            state.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let launcher = launcher.to_string_lossy().into_owned();
    let envs = [("ROBLOX_STUDIO_MCP", launcher.as_str()), ("RBLX_HARNESS_TESTING", "1")];
    let response = mcp::call_env(
        &root,
        &home,
        &envs,
        "performance_audit",
        json!({"studio_id": "fake", "paths": ["ReplicatedStorage"]}),
    );
    let report = &response["structuredContent"];
    assert_eq!(report["status"], "failed", "{response}");
    let findings = report["findings"].as_array().unwrap();
    for (case, path) in fixtures.cases.iter().zip(&paths) {
        let mut observed = BTreeSet::new();
        for finding in findings.iter().filter(|finding| finding["path"] == *path) {
            let id = finding["id"].as_str().unwrap();
            let severity = match id {
                "OPT24" | "OPT25" => "error",
                "OPT26" => "advisory",
                "GATE4" => panic!("{}: {finding}", case.name),
                _ => continue,
            };
            assert_eq!(finding["severity"], severity, "{finding}");
            observed.insert(id.to_owned());
        }
        assert_eq!(observed, case.rules, "{}: {report}", case.name);
    }
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
}
