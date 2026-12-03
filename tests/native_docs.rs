use std::{fs, path::Path, process::Command};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/package_index");

fn copy_tree(from: &Path, to: &Path) {
    for entry in walkdir::WalkDir::new(from) {
        let entry = entry.unwrap();
        let target = to.join(entry.path().strip_prefix(from).unwrap());
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target).unwrap();
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

#[cfg(unix)]
fn link(project: &Path, region: &str, name: &str) {
    let target = project
        .join("rblx-harness/packages")
        .join(region)
        .join(name);
    let dir = project.join("shared/src").join(region);
    fs::create_dir_all(&dir).unwrap();
    std::os::unix::fs::symlink(target, dir.join(name)).unwrap();
}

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

#[cfg(unix)]
#[test]
fn package_and_tool_indexes_report_drift_headers_and_untyped_functions() {
    if !rblx_harness::gates::bundled_tool("lute").is_file() {
        println!("UNRUN|package index checks require lute");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy_tree(&Path::new(FIXTURE).join("project"), root);
    copy_tree(
        &Path::new(FIXTURE).join("packages"),
        &root.join("rblx-harness/packages"),
    );
    for name in ["Good.luau", "NoHeader.luau", "Untyped.luau", "Vendor.luau"] {
        link(root, "ReplicatedStorage/Packages", name);
    }
    link(root, "ReplicatedStorage/Types", "Shop.luau");

    // Before generation: both indexes drift; only harness-owned modules are judged.
    let errors = rblx_harness::docs::check(root);
    let expected_modules = [
        "module header is absent: shared/src/ReplicatedStorage/Packages/NoHeader.luau",
        "public function is untyped: shared/src/ReplicatedStorage/Packages/Untyped.luau:5 Untyped.Join",
    ];
    assert!(
        errors
            .iter()
            .any(|e| e.contains("TOOLS.md harness entries are stale")),
        "{errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("PACKAGES.md is stale")),
        "{errors:?}"
    );
    for expected in expected_modules {
        assert!(
            errors.iter().any(|e| e.starts_with(expected)),
            "{expected}: {errors:?}"
        );
    }
    assert_eq!(errors.len(), 4, "{errors:?}");

    // Generation writes both indexes; a second run changes nothing.
    assert_eq!(docs(root, "tools"), "docs|WRITTEN|TOOLS.md\n");
    assert_eq!(docs(root, "packages"), "docs|WRITTEN|PACKAGES.md\n");
    assert_eq!(docs(root, "packages"), "docs|CURRENT|PACKAGES.md\n");
    let packages = fs::read_to_string(root.join("PACKAGES.md")).unwrap();
    let expected = fs::read_to_string(Path::new(FIXTURE).join("PACKAGES.md")).unwrap();
    assert_eq!(packages, expected);
    let tools = fs::read_to_string(root.join("TOOLS.md")).unwrap();
    assert!(tools.contains("| `harness docs --help` |"), "{tools}");
    assert!(tools.contains("| Find code | `find_function` | Use before writing a helper"));

    let errors = rblx_harness::docs::check(root);
    assert_eq!(errors.len(), 2, "{errors:?}");
    for (error, expected) in errors.iter().zip(expected_modules) {
        assert!(error.starts_with(expected), "{error}");
    }

    // A changed module makes the package index drift again.
    let local = root.join("shared/src/ReplicatedStorage/Modules/Local.luau");
    let source = fs::read_to_string(&local).unwrap();
    fs::write(
        &local,
        source.replace("Project-owned module", "Renamed module"),
    )
    .unwrap();
    let errors = rblx_harness::docs::check(root);
    assert!(
        errors.iter().any(|e| e.contains("PACKAGES.md is stale")),
        "{errors:?}"
    );
    let check = Command::new(env!("CARGO_BIN_EXE_harness"))
        .arg("--root")
        .arg(root)
        .args(["docs", "packages", "--check"])
        .output()
        .unwrap();
    assert_eq!(check.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&check.stdout),
        "docs|STALE|PACKAGES.md\n"
    );
}
