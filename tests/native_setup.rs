use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");

fn put(root: &Path, name: &str, data: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}
fn read(root: &Path, name: &str) -> String {
    fs::read_to_string(root.join(name)).unwrap()
}
fn json_file(root: &Path, name: &str) -> Value {
    serde_json::from_str(&read(root, name)).unwrap()
}
fn command(root: &Path, args: &[&str], envs: &[(&str, &Path)]) -> Output {
    let mut cmd = Command::new(BIN);
    cmd.arg("--root")
        .arg(root)
        .args(args)
        .env("RBLX_HARNESS_TESTING", "1");
    for (key, value) in envs {
        cmd.env(key, value);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
fn project() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(SOURCE, dir.path().join("rblx-harness")).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(SOURCE, dir.path().join("rblx-harness")).unwrap();
    put(
        dir.path(),
        "manifest.json",
        r#"{"places":["Lobby"],"assets":[]}"#,
    );
    dir
}
fn setup(root: &Path) {
    command(
        root,
        &["setup", "--project", root.to_str().unwrap(), "--from-state"],
        &[],
    );
}
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let dest = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &dest);
        } else if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), dest).unwrap();
        }
    }
}
fn stdout(out: Output) -> String {
    String::from_utf8(out.stdout).unwrap()
}
fn agent_names(root: &Path, host: &str, ext: &str) {
    for name in [
        "debugger",
        "implementer",
        "optimizer",
        "researcher",
        "reviewer",
    ] {
        assert!(root.join(format!(".{host}/agents/{name}.{ext}")).is_file());
    }
}
fn assert_cleanup_hooks(doc: &Value) {
    for event in ["SubagentStop", "SessionEnd"] {
        let entries = doc["hooks"][event].as_array().unwrap();
        assert!(
            entries.iter().any(|entry| {
                let command = entry["hooks"][0]["command"].as_str().unwrap_or("");
                command.contains("hook")
                    && command.contains("coord")
                    && entry["hooks"][0]["timeout"] == 5
            }),
            "missing cleanup hook for {event}: {entries:?}"
        );
    }
}

fn assert_mcp_registration(root: &Path, expected_exe: &Path) {
    let codex: Value = toml::from_str(&read(root, ".codex/config.toml")).unwrap();
    let claude = json_file(root, ".mcp.json");
    assert_eq!(claude["mcpServers"]["rblx_harness"]["type"], "stdio");
    for entry in [
        &codex["mcp_servers"]["rblx_harness"],
        &claude["mcpServers"]["rblx_harness"],
    ] {
        let executable = Path::new(entry["command"].as_str().unwrap());
        assert_eq!(executable, expected_exe.canonicalize().unwrap());
        assert_eq!(
            entry["args"],
            json!(["--root", root.canonicalize().unwrap(), "mcp"])
        );
    }
}

#[test]
fn harness_setup_rebuilds_ignored_codex_and_claude_code_support_and_all_source_skills() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for name in ["shared", "openai", "anthropic"] {
        copy_tree(&PathBuf::from(SOURCE).join(name), &root.join(name));
    }
    fs::copy(BIN, root.join("harness")).unwrap();
    let run = || {
        let out = Command::new(root.join("harness"))
            .current_dir(root)
            .args(["setup", "--harness"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run();
    assert_mcp_registration(root, &root.join("harness"));
    agent_names(root, "codex", "toml");
    agent_names(root, "claude", "md");
    assert_cleanup_hooks(&json_file(root, ".codex/hooks.json"));
    let settings = json_file(root, ".claude/settings.json");
    assert_cleanup_hooks(&settings);
    assert_eq!(settings["env"]["MAX_MCP_OUTPUT_TOKENS"], "6000");
    for skill in [
        "rblx-debug",
        "rblx-gui",
        "rblx-new-game",
        "rblx-optimize",
        "rblx-plan",
        "rblx-review",
        "rblx-test",
        "rblx-writer",
    ] {
        for host in [".agents", ".claude"] {
            let path = root.join(host).join("skills").join(skill);
            assert!(fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink());
            assert!(path.join("SKILL.md").is_file());
        }
    }
    assert!(!root.join(".roblox").exists());
    let before = read(root, ".claude/settings.json");
    run();
    assert_eq!(before, read(root, ".claude/settings.json"));
}

#[test]
fn project_setup_installs_shared_rules_and_preserves_tool_reference() {
    let dir = project();
    let root = dir.path();
    put(root, "AGENTS.md", "# Local instructions\n\nKeep this.\n");

    setup(root);

    let agents = read(root, "AGENTS.md");
    for host in [".agents", ".claude"] {
        assert!(root
            .join(host)
            .join("skills/rblx-review/SKILL.md")
            .is_file());
    }
    let rule = "Do not edit `rblx-harness/` from this project. Propose all harness changes as prompts to run in the `rblx-harness/` project itself.";
    assert!(agents.contains(rule));
    for section in ["## Writing", "## Tools", "## Modules"] {
        assert!(agents.contains(section), "missing {section}");
    }
    assert!(agents.ends_with("# Local instructions\n\nKeep this.\n"));
    let pointers = "[TOOLS.md](TOOLS.md) indexes project and harness commands; read the entry a task needs.\n[PACKAGES.md](PACKAGES.md) indexes shared modules and public types; check it before writing a helper.\n\n";
    assert!(agents.contains(pointers));
    assert!(!agents.lines().any(|line| line == "@TOOLS.md"));
    assert_eq!(read(root, "CLAUDE.md"), "@AGENTS.md\n");

    let tools = read(root, "TOOLS.md");
    assert!(tools.contains("rblx-harness/TOOLS.md#conventions"));
    assert!(tools.contains("<!-- BEGIN rblx-harness tools -->\n## harness\n"));
    assert!(tools.contains("| Find code | `find_function` | Use before writing a helper"));
    assert!(read(root, "PACKAGES.md").starts_with("# Packages\n"));
    let customized = format!("{tools}\n## Project tool\n");
    put(root, "TOOLS.md", &customized);

    let local_prefix = "# More local instructions\n\nKeep this too.\n\n";
    let legacy_agents = agents
        .replace(&format!("{rule}\n\n"), "")
        .replace(pointers, "@TOOLS.md\n\n");
    put(root, "AGENTS.md", &format!("{local_prefix}{legacy_agents}"));
    let legacy_claude = "<!-- BEGIN rblx-harness Claude Code import -->\n@AGENTS.md\n\nDelegate specialist work to the matching project subagent; do not perform it inline.\n<!-- END rblx-harness Claude Code import -->\n";
    put(root, "CLAUDE.md", legacy_claude);

    setup(root);

    let upgraded_agents = format!("{local_prefix}{agents}");
    assert_eq!(read(root, "AGENTS.md"), upgraded_agents);
    assert_eq!(read(root, "TOOLS.md"), customized);
    assert_eq!(read(root, "CLAUDE.md"), "@AGENTS.md\n");

    let custom_claude = "\n## Claude instructions\n\nKeep this too.\n";
    put(
        root,
        "CLAUDE.md",
        &format!("{legacy_claude}{custom_claude}"),
    );
    setup(root);
    let upgraded_claude = format!("@AGENTS.md\n{custom_claude}");
    assert_eq!(read(root, "CLAUDE.md"), upgraded_claude);
    setup(root);
    assert_eq!(read(root, "AGENTS.md"), upgraded_agents);
    assert_eq!(read(root, "CLAUDE.md"), upgraded_claude);
}

#[test]
fn project_setup_preserves_alternate_module_forms() {
    let dir = project();
    let root = dir.path();
    put(
        root,
        "manifest.json",
        r#"{"places":["Lobby"],"assets":["services"]}"#,
    );
    let services = root.join("shared/src/ServerScriptService/Services");
    let overrides = ["Updates.luau", "Payments/init.luau", "PlayerData.luau"];
    for path in overrides {
        put(&services, path, "return {}\n");
    }

    let output = stdout(command(
        root,
        &["setup", "--project", root.to_str().unwrap(), "--from-state"],
        &[],
    ));

    for path in ["Updates", "Payments.luau", "PlayerData"] {
        assert!(
            matches!(fs::symlink_metadata(services.join(path)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound),
            "setup created {path}"
        );
    }
    for path in overrides {
        assert_eq!(read(&services, path), "return {}\n");
    }
    let ignore = read(&services, ".gitignore");
    for name in ["Updates", "Payments.luau", "PlayerData"] {
        assert!(!ignore.lines().any(|line| line == name), "{ignore}");
    }
    assert!(output
        .lines()
        .any(|line| line.starts_with("links|services|") && line.ends_with("|preserved=3")));
}

#[test]
fn codex_config_merge_preserves_custom_tables() {
    let dir = project();
    let root = dir.path();
    put(root, ".codex/config.toml", "[custom]\nvalue = 7\n");
    setup(root);
    let first = read(root, ".codex/config.toml");
    let config: toml::Value = toml::from_str(&first).unwrap();
    assert_eq!(config["custom"]["value"].as_integer(), Some(7));
    assert_eq!(config["tool_output_token_limit"].as_integer(), Some(6000));
    setup(root);
    assert_eq!(first, read(root, ".codex/config.toml"));
}

#[test]
fn setup_registers_both_mcp_hosts_and_keeps_server_configuration() {
    let dir = project();
    let root = dir.path();
    put(
        root,
        ".codex/config.toml",
        r#"# Keep this comment
mcp_servers = { custom = { command = "custom" }, rblx_harness = { command = "harness", args = ["--root", "/old/project", "mcp"], enabled = false } }
"#,
    );
    put(
        root,
        ".mcp.json",
        &json!({
            "custom_setting": true,
            "mcpServers": {
                "custom": {"type": "http", "url": "https://example.com/mcp"},
                "rblx_harness": {"command": "harness", "args": ["mcp"], "env": {"KEEP": "yes"}}
            }
        })
        .to_string(),
    );
    setup(root);
    let exe = root
        .join(".agents/bin")
        .join(format!("harness{}", std::env::consts::EXE_SUFFIX));
    assert_mcp_registration(root, &exe);
    let toml = read(root, ".codex/config.toml");
    let json = read(root, ".mcp.json");
    let codex: Value = toml::from_str(&toml).unwrap();
    let claude: Value = serde_json::from_str(&json).unwrap();
    assert!(toml.contains("# Keep this comment"));
    assert_eq!(codex["mcp_servers"]["custom"]["command"], "custom");
    assert_eq!(codex["mcp_servers"]["rblx_harness"]["enabled"], false);
    assert_eq!(claude["custom_setting"], true);
    assert_eq!(
        claude["mcpServers"]["custom"]["url"],
        "https://example.com/mcp"
    );
    assert_eq!(claude["mcpServers"]["rblx_harness"]["env"]["KEEP"], "yes");
    setup(root);
    assert_eq!(toml, read(root, ".codex/config.toml"));
    assert_eq!(json, read(root, ".mcp.json"));
}

#[test]
fn setup_preserves_an_unrelated_mcp_server_with_the_reserved_name() {
    let dir = project();
    let root = dir.path();
    let codex = "[mcp_servers.other]\ncommand = 'other'\n";
    let claude = r#"{"mcpServers":{"rblx_harness":{"type":"http","url":"https://example.com"}}}"#;
    put(root, ".codex/config.toml", codex);
    put(root, ".mcp.json", claude);
    let out = Command::new(BIN)
        .current_dir(root)
        .args(["setup", "--project", ".", "--from-state"])
        .env("RBLX_HARNESS_TESTING", "1")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("rblx_harness is in use"));
    assert_eq!(codex, read(root, ".codex/config.toml"));
    assert_eq!(claude, read(root, ".mcp.json"));
}

#[test]
fn setup_keeps_project_mcp_registration_out_of_linked_user_config() {
    let dir = project();
    let root = dir.path();
    let personal = tempfile::tempdir().unwrap();
    let existing = "[mcp_servers.personal]\ncommand = 'personal'\n";
    put(personal.path(), "config.toml", existing);
    fs::create_dir(root.join(".codex")).unwrap();
    let source = personal.path().join("config.toml");
    let local = root.join(".codex/config.toml");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&source, &local).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&source, &local).unwrap();
    let out = Command::new(BIN)
        .current_dir(root)
        .args(["setup", "--project", ".", "--from-state"])
        .env("RBLX_HARNESS_TESTING", "1")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("resolves outside the project"));
    assert_eq!(read(personal.path(), "config.toml"), existing);
    assert!(!root.join(".mcp.json").exists());
}

#[test]
fn claude_settings_merge_preserves_custom_values() {
    let dir = project();
    let root = dir.path();
    put(root, ".claude/settings.json", &json!({"custom":{"value":7},"env":{"MAX_MCP_OUTPUT_TOKENS":"9000"},"permissions":{"allow":["Bash(custom)"]}}).to_string());
    setup(root);
    let first = read(root, ".claude/settings.json");
    let doc: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(doc["custom"]["value"], 7);
    assert_eq!(doc["env"]["MAX_MCP_OUTPUT_TOKENS"], "9000");
    assert_eq!(doc["env"]["BASH_MAX_OUTPUT_LENGTH"], "24000");
    let allow = doc["permissions"]["allow"].as_array().unwrap();
    assert!(allow.contains(&json!("Bash(custom)")) && allow.contains(&json!("Agent(researcher)")));
    setup(root);
    assert_eq!(first, read(root, ".claude/settings.json"));
}

#[test]
fn claude_roblox_settings_profile_allows_the_harness_cache_and_remains_optional() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let home = root.join("claude");
    let env = [("CLAUDE_CONFIG_DIR", home.as_path())];
    assert!(stdout(command(root, &["setup", "permissions"], &env)).contains("ABSENT"));
    assert!(!home.exists());
    assert!(
        stdout(command(root, &["setup", "permissions", "--install"], &env)).contains("INSTALLED")
    );
    let name = "claude/rblx-harness-roblox.json";
    let first = read(root, name);
    let doc: Value = serde_json::from_str(&first).unwrap();
    assert!(doc["sandbox"]["filesystem"]["allowWrite"]
        .as_array()
        .unwrap()
        .contains(&json!("~/.cache/harness")));
    assert!(doc["sandbox"]["network"]["allowedDomains"]
        .as_array()
        .unwrap()
        .contains(&json!("github.com")));
    assert!(!home.join("settings.json").exists());
    assert!(
        stdout(command(root, &["setup", "permissions", "--install"], &env)).contains("PRESENT")
    );
    assert_eq!(first, read(root, name));
}

#[test]
fn native_codex_migration_and_consolidated_commands() {
    let dir = project();
    let root = dir.path();
    let legacy = "PYTHONDONTWRITEBYTECODE=1 python3 \"$(git rev-parse --show-toplevel)/openai/hooks/adapter.py\" --host codex --event PreToolUse --hook-scope project";
    let custom = json!({"matcher":"Bash", "hooks":[{"type":"command","command":"custom-check"}]});
    put(root, ".codex/hooks.json", &json!({"custom":42,"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":legacy}]},custom]}}).to_string());
    setup(root);
    let hooks = json_file(root, ".codex/hooks.json");
    assert_eq!(hooks["custom"], 42);
    assert_eq!(hooks["hooks"]["PreToolUse"], json!([custom]));
    assert_cleanup_hooks(&hooks);
    agent_names(root, "codex", "toml");
    let first = read(root, ".codex/hooks.json");
    setup(root);
    assert_eq!(first, read(root, ".codex/hooks.json"));
    let home = root.join("codex-home");
    let env = [("CODEX_HOME", home.as_path())];
    assert!(stdout(command(root, &["setup", "codex-permissions"], &env)).contains("ABSENT"));
    command(root, &["setup", "codex-permissions", "--install"], &env);
    let config = read(root, "codex-home/config.toml");
    let parsed: toml::Value = toml::from_str(&config).unwrap();
    assert_eq!(
        parsed["permissions"]["Roblox"]["filesystem"]["~/.cache/harness"].as_str(),
        Some("write")
    );
    command(root, &["setup", "codex-permissions", "--install"], &env);
    assert_eq!(config, read(root, "codex-home/config.toml"));
}

#[test]
fn native_claude_code_settings_agents_hook_migration_and_permission_profile() {
    let dir = project();
    let root = dir.path();
    let retired = json!({"type":"command","command":"python3","args":["-B","${CLAUDE_PROJECT_DIR}/.roblox-harness/claude/hooks/adapter.py","--host","claude","--event","PreToolUse","--hook-scope","project"]});
    let custom = json!({"type":"command","command":"custom-check"});
    put(root, ".claude/settings.json", &json!({"custom":true,"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[retired,custom]}]}}).to_string());
    setup(root);
    let doc = json_file(root, ".claude/settings.json");
    assert_eq!(doc["custom"], true);
    assert_eq!(doc["hooks"]["PreToolUse"][0]["hooks"], json!([custom]));
    assert_cleanup_hooks(&doc);
    agent_names(root, "claude", "md");
    assert!(!root.join(".claude/skills/rblx-new-game").exists());
    let first = read(root, ".claude/settings.json");
    setup(root);
    assert_eq!(first, read(root, ".claude/settings.json"));
    let home = root.join("profile-home");
    let env = [("CLAUDE_CONFIG_DIR", home.as_path())];
    put(root, "profile-home/rblx-harness-roblox.json", &json!({"sandbox":{"filesystem":{"allowWrite":["/custom"]},"network":{"allowedDomains":["example.com"]}},"custom":7}).to_string());
    command(root, &["setup", "claude-permissions", "--install"], &env);
    let profile = json_file(root, "profile-home/rblx-harness-roblox.json");
    assert_eq!(profile["custom"], 7);
    let writes = profile["sandbox"]["filesystem"]["allowWrite"]
        .as_array()
        .unwrap();
    assert!(writes.contains(&json!("/custom")) && writes.contains(&json!("~/.cache/harness")));
    let domains = profile["sandbox"]["network"]["allowedDomains"]
        .as_array()
        .unwrap();
    assert!(domains.contains(&json!("example.com")) && domains.contains(&json!("github.com")));
    let first = read(root, "profile-home/rblx-harness-roblox.json");
    command(root, &["setup", "claude-permissions", "--install"], &env);
    assert_eq!(first, read(root, "profile-home/rblx-harness-roblox.json"));
}

#[test]
fn setup_reports_a_stale_harness_binary_with_the_install_command() {
    let temp = tempfile::tempdir().unwrap();
    let checkout = temp.path().join("rblx-harness");
    fs::create_dir_all(checkout.join("src")).unwrap();
    fs::create_dir_all(checkout.join("tools/bin")).unwrap();
    fs::write(checkout.join("src/lib.rs"), "// source").unwrap();
    fs::write(checkout.join("Cargo.toml"), "[package]").unwrap();
    let installed = temp.path().join("harness");
    fs::write(&installed, "binary").unwrap();
    let old = filetime::FileTime::from_unix_time(1_000_000, 0);
    let mid = filetime::FileTime::from_unix_time(2_000_000, 0);
    let new = filetime::FileTime::from_unix_time(3_000_000, 0);
    filetime::set_file_mtime(checkout.join("Cargo.toml"), old).unwrap();
    filetime::set_file_mtime(&installed, mid).unwrap();
    filetime::set_file_mtime(checkout.join("src/lib.rs"), new).unwrap();
    let line = rblx_harness::setup::stale_binary(&checkout, &installed).expect("stale binary reported");
    assert!(line.starts_with("harness-binary|STALE|"), "{line}");
    assert!(line.contains("predates src/lib.rs"), "{line}");
    assert!(line.contains(&format!(
        "{}/tools/cargo-clean.sh install --path {} --locked",
        checkout.display(),
        checkout.display()
    )));
    // A downloaded toolchain binary is not checkout source.
    filetime::set_file_mtime(checkout.join("src/lib.rs"), old).unwrap();
    fs::write(checkout.join("tools/bin/lute"), "tool").unwrap();
    filetime::set_file_mtime(checkout.join("tools/bin/lute"), new).unwrap();
    assert_eq!(rblx_harness::setup::stale_binary(&checkout, &installed), None);
    assert_eq!(rblx_harness::setup::stale_binary(&checkout, &temp.path().join("absent")), None);
}
