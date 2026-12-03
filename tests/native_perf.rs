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
    let root = temp.path();
    let fixtures: Fixtures =
        toml::from_str(include_str!("fixtures/microprofiler-audit.toml")).unwrap();
    let paths = fixtures
        .cases
        .iter()
        .map(|case| {
            let path = format!("{}.luau", case.name);
            fs::write(root.join(&path), &case.source).unwrap();
            path
        })
        .collect::<Vec<_>>();
    let response = mcp::call(root, root, "performance_audit", json!({"paths": paths}));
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
}
