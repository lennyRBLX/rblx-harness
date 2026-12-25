use std::{fs, path::Path, process::Command};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/package_index");

fn docs(root: &Path, family: &str) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_harness"))
        .arg("--root")
        .arg(root)
        .args(["docs", family])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn tool_index_drift_is_reported_and_regenerated() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("TOOLS.md"), "# Tools\n\n## harness\n\nstale\n").unwrap();

    let errors = rblx_harness::docs::check_tools(root);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("TOOLS.md harness entries are stale"), "{errors:?}");

    // Generation writes the tool index; no module index exists any more.
    assert_eq!(docs(root, "tools"), "docs|WRITTEN|TOOLS.md\n");
    assert_eq!(docs(root, "tools"), "docs|CURRENT|TOOLS.md\n");
    let tools = fs::read_to_string(root.join("TOOLS.md")).unwrap();
    assert!(tools.contains("| `harness docs --help` |"), "{tools}");
    assert!(tools.contains("| Find code | `project_inspect`, `search_scripts` |"), "{tools}");
    assert!(!tools.contains("PACKAGES.md"), "{tools}");
    assert!(!root.join("PACKAGES.md").exists());
    let retired = Command::new(env!("CARGO_BIN_EXE_harness"))
        .arg("--root")
        .arg(root)
        .args(["docs", "packages"])
        .output()
        .unwrap();
    assert!(!retired.status.success());
    assert!(rblx_harness::docs::check_tools(root).is_empty());
}

/// The module rules judge harness-owned modules of a Studio `SourceSet` by WRIT66 and WRIT67.
#[test]
fn module_rules_judge_studio_sources() {
    if !rblx_harness::gates::bundled_tool("lute").is_file() {
        println!("UNRUN|module checks require lute");
        return;
    }
    use rblx_harness::source::{SourceEntry, SourceSet};
    let packages = Path::new(FIXTURE).join("packages/ReplicatedStorage/Packages");
    let mut entries = Vec::new();
    for name in ["Good", "NoHeader", "Untyped"] {
        let text = fs::read_to_string(packages.join(format!("{name}.luau"))).unwrap();
        entries.push(SourceEntry {
            instance_path: format!("ReplicatedStorage/Packages/{name}"),
            class_name: "ModuleScript".into(),
            run_context: None,
            digest: rblx_harness::source_digest::digest(text.as_bytes()),
            text: text.into(),
        });
    }
    let set = SourceSet {
        place_id: 1,
        entries,
    };
    let selected = set.entries.iter().map(|e| e.instance_path.clone()).collect();
    let errors = rblx_harness::docs::module_errors(&set, selected, &|p| p.to_string());
    assert_eq!(
        errors,
        vec![
            "module header is absent: ReplicatedStorage/Packages/NoHeader (start with a one-sentence `--` comment)".to_string(),
            "public function is untyped: ReplicatedStorage/Packages/Untyped:5 Untyped.Join (annotate every parameter and the return)".to_string(),
        ]
    );
}
