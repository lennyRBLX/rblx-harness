#[path = "support/mcp.rs"]
mod mcp;

use serde_json::json;
use std::{fs, path::Path, process::Command};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");
const SUPPORTED: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

fn project(root: &Path) {
    fs::write(root.join(".roblox"), "").unwrap();
    fs::write(root.join("manifest.json"), "{\"schema\":1}").unwrap();
    fs::write(root.join("AGENTS.md"), "## places\n\nLobby|920587237\n").unwrap();
}

fn hook(root: &Path, home: &Path) -> String {
    let out = Command::new(BIN)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("RBLX_HARNESS_TESTING")
        .arg("--root")
        .arg(root)
        .args(["hook", "session-start"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn harness_hash(name: &str) -> String {
    let sums = fs::read_to_string(Path::new(SOURCE).join("tools/luau-lsp/SHA256SUMS")).unwrap();
    let line = sums
        .lines()
        .find(|l| l.ends_with(&format!(" {name}")))
        .unwrap();
    line[..8].to_string()
}

#[test]
fn session_start_shipped_sums_match_the_harness_copies() {
    use sha2::{Digest, Sha256};
    let dir = Path::new(SOURCE).join("tools/luau-lsp");
    for line in fs::read_to_string(dir.join("SHA256SUMS")).unwrap().lines() {
        let (hash, name) = line.split_once("  ").unwrap();
        let actual = hex::encode(Sha256::digest(fs::read(dir.join(name)).unwrap()));
        assert_eq!(actual, hash, "tools/luau-lsp/{name}; regenerate SHA256SUMS");
    }
}

#[test]
fn session_start_hook_installs_into_a_temporary_home_and_then_matches() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let home = tmp.path().join("home");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&home).unwrap();
    assert!(hook(&root, &home).contains("session-start|SKIPPED|"));
    assert!(!home.join(".local").exists());
    project(&root);
    let first = hook(&root, &home);
    if !SUPPORTED {
        assert!(first.contains("luau-lsp|BLOCKED|"), "{first}");
        return;
    }
    let lsp = harness_hash("luau-lsp");
    let plugin = harness_hash("LuauLSPCompanion.rbxmx");
    assert!(
        first.contains(&format!("luau-lsp|INSTALLED|sha256:{lsp}")),
        "{first}"
    );
    assert!(
        first.contains(&format!("companion|INSTALLED|sha256:{plugin}")),
        "{first}"
    );
    assert!(
        first.contains("lsp-broker|STARTED") || first.contains("lsp-broker|STARTING"),
        "{first}"
    );
    assert!(first.contains("lsp:Lobby|"), "{first}");
    assert!(first.contains("|127.0.0.1:"), "{first}");
    let installed = home.join(".local/bin/luau-lsp");
    let mut bytes = fs::read(&installed).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    fs::write(&installed, &bytes).unwrap();
    let second = hook(&root, &home);
    assert!(
        second.contains(&format!("luau-lsp|INSTALLED|sha256:{lsp}")),
        "{second}"
    );
    assert!(
        second.contains(&format!("companion|OK|sha256:{plugin}")),
        "{second}"
    );
    let kept = fs::read_dir(home.join(".local/bin"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("luau-lsp.replaced-")
        })
        .count();
    assert_eq!(kept, 1);
    let version = Command::new(&installed).arg("--version").output().unwrap();
    assert!(String::from_utf8_lossy(&version.stdout).contains("1.70.1"));
    let third = hook(&root, &home);
    assert!(
        third.contains(&format!("luau-lsp|OK|sha256:{lsp}")),
        "{third}"
    );
    assert!(
        third.contains("lsp-broker|OK|running"),
        "a second session reuses the broker: {third}"
    );
    stop_broker(&root, &home);
}

fn stop_broker(root: &Path, home: &Path) {
    let _ = Command::new(BIN)
        .env("HOME", home)
        .arg("--root")
        .arg(root)
        .args(["lsp", "stop"])
        .output();
}

#[test]
fn session_start_runs_when_the_mcp_server_starts() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let home = tmp.path().join("home");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&home).unwrap();
    project(&root);
    let result = mcp::call(
        &root,
        &home,
        "microprofiler_scopes",
        json!({"scopes":["Render"]}),
    );
    assert!(result.get("isError").is_none_or(|e| e == false), "{result}");
    assert_eq!(home.join(".local/bin/luau-lsp").is_file(), SUPPORTED);
    let status = fs::read_dir(home.join(".cache/harness/lsp"))
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().starts_with("status-"));
    stop_broker(&root, &home);
    assert!(status);
}

#[test]
fn session_start_names_hooks_that_differ_from_what_setup_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    let home = tmp.path().join("home");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&home).unwrap();
    let root = root.canonicalize().unwrap();
    project(&root);
    #[cfg(unix)]
    std::os::unix::fs::symlink(SOURCE, root.join("rblx-harness")).unwrap();
    fs::write(root.join("manifest.json"), r#"{"places":["Lobby"],"assets":[]}"#).unwrap();
    let out = Command::new(BIN)
        .arg("--root")
        .arg(&root)
        .args(["setup", "--project", root.to_str().unwrap(), "--from-state"])
        .env("HOME", &home)
        .env("RBLX_HARNESS_TESTING", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let settings = root.join(".claude/settings.json");
    let written = fs::read_to_string(&settings).unwrap();
    // The project's own hooks and the order of entries do not count as a difference.
    let mut doc: serde_json::Value = serde_json::from_str(&written).unwrap();
    let post = doc["hooks"]["PostToolUse"].as_array_mut().unwrap();
    post.reverse();
    post.push(json!({"matcher": "^Bash$", "hooks": [{"type": "command", "command": "true"}]}));
    fs::write(&settings, doc.to_string()).unwrap();
    let current = hook(&root, &home);
    assert!(!current.contains("hooks|"), "{current}");

    // Hooks from an older setup, without `--root`, and a dropped event.
    let old = written.replace(r#" --root \"${CLAUDE_PROJECT_DIR}\" hook coord"#, " hook coord");
    assert_ne!(old, written);
    let mut doc: serde_json::Value = serde_json::from_str(&old).unwrap();
    doc["hooks"].as_object_mut().unwrap().remove("PreToolUse");
    let old = doc.to_string();
    fs::write(&settings, &old).unwrap();
    let stale = hook(&root, &home);
    let line = format!(
        "hooks|STALE|.claude/settings.json PreToolUse, .claude/settings.json SessionEnd, \
         .claude/settings.json SubagentStop|run `harness setup --project {} --from-state`",
        root.display()
    );
    assert_eq!(stale.lines().filter(|l| l.starts_with("hooks|")).collect::<Vec<_>>(), [line.as_str()], "{stale}");
    assert_eq!(fs::read_to_string(&settings).unwrap(), old, "the check writes nothing");
    stop_broker(&root, &home);
}
