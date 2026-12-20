use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");

fn project(manifest: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(SOURCE, dir.path().join("rblx-harness")).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(SOURCE, dir.path().join("rblx-harness")).unwrap();
    fs::write(dir.path().join("manifest.json"), manifest).unwrap();
    dir
}

fn project_section(root: &Path) -> String {
    let out = Command::new(BIN)
        .arg("--root")
        .arg(root)
        .args(["setup", "--project", root.to_str().unwrap(), "--from-state"])
        .env("RBLX_HARNESS_TESTING", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let agents = fs::read_to_string(root.join("AGENTS.md")).unwrap();
    let start = agents.find("\n## project\n").expect("## project section");
    let rest = &agents[start + 1..];
    let end = rest.find("\n## places").expect("## places section");
    rest[..end].to_string()
}

#[test]
fn project_scope_lists_out_of_scope_systems_only_when_recorded() {
    let present = project(
        r#"{"places":["Lobby"],"assets":[],"gameplay":"Fight and respawn.","out_of_scope":["water", " swimming ", ""]}"#,
    );
    let section = project_section(present.path());
    assert!(
        section.contains("Gameplay loop: Fight and respawn.\n\nServices: none\n\nControllers: none\n\nOut of scope: water, swimming\n"),
        "{section}"
    );

    for manifest in [
        r#"{"places":["Lobby"],"assets":[]}"#,
        r#"{"places":["Lobby"],"assets":[],"out_of_scope":[]}"#,
    ] {
        let absent = project(manifest);
        let section = project_section(absent.path());
        assert!(section.contains("Controllers: none\n"), "{section}");
        assert!(!section.contains("Out of scope"), "{section}");
    }
}
