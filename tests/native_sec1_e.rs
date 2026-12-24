//! Project-root discovery for hooks, the spill guard, the Studio drive lease, the MCP surface
//! (instruction groups, `--list`, `--version`, output schemas), API notes and house entries,
//! workspace symbols by script name with line counts, and Markdown link checks.
#[path = "support/git.rs"]
mod git;
#[path = "support/mcp.rs"]
mod mcp;

use flate2::{write::GzEncoder, Compression};
use rblx_harness::lsp::{port, probe_info, send, BrokerFiles};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");
const SUPPORTED: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));
/// Port 27590, apart from the other broker tests.
const PLACE: u64 = 12768 * 1000 + 7590;

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Runs the harness in `dir` with `stdin`, without `--root` unless `args` has one.
fn run_in(dir: &Path, home: &Path, args: &[&str], stdin: Option<&str>) -> Output {
    let mut child = Command::new(BIN)
        .current_dir(dir)
        .args(args)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("RBLX_HARNESS_TESTING", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    if let Some(stdin) = stdin {
        input.write_all(stdin.as_bytes()).unwrap();
    }
    drop(input);
    child.wait_with_output().unwrap()
}

fn hook_json(out: &Output) -> Value {
    assert_eq!(out.status.code(), Some(0), "{}", text(out));
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{}", text(out)))
}

/// The guard fixture's fake Studio over `state`.
fn guard_studio(state: &Path, scripts: Value) -> String {
    fs::write(
        state,
        json!({"place_id": 4242, "studios": [{"id": "fake", "name": "Game", "mode": "Edit",
            "placeId": 4242, "persistedToCloud": true}], "scripts": scripts})
        .to_string(),
    )
    .unwrap();
    format!(
        "/usr/bin/python3 '{}' '{}'",
        Path::new(SOURCE)
            .join("tests/fixtures/guards/fake_studio.py")
            .display(),
        state.display()
    )
}

// ---------------------------------------------------------------------------------------------
// Hooks find the project root

#[test]
fn hook_root_check_studio_changed_from_a_subfolder_resolves_the_place() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let project = tmp.path().join("game");
    let sub = project.join(".references/destruction");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(&home).unwrap();
    fs::write(project.join("manifest.json"), r#"{"schema":1}"#).unwrap();
    fs::write(project.join("AGENTS.md"), "# Game\n\n## places\n\nGame|4242\n").unwrap();
    // A recorded session-start blocker makes the language server refuse at once, so the
    // answer shows how far place resolution got without starting a broker.
    let status = rblx_harness::session_start::status_file(&home, &project);
    fs::create_dir_all(status.parent().unwrap()).unwrap();
    fs::write(&status, json!({"blockers": ["luau-lsp|BLOCKED|test"]}).to_string()).unwrap();
    let cmd = guard_studio(
        &tmp.path().join("studio.json"),
        json!([{"path": "ReplicatedStorage/Shop", "class": "ModuleScript", "source": "return 1\n"}]),
    );
    let event = json!({"hook_event_name": "PostToolUse",
        "tool_name": "mcp__Roblox_Studio__multi_edit",
        "tool_input": {"file_path": "game.ReplicatedStorage.Shop", "studio_id": "fake",
                       "datamodel_type": "Edit", "edits": []}})
    .to_string();
    let changed = ["check", "studio", "--changed", "--studio-id", "fake", "--mcp-cmd", cmd.as_str()];
    // From a subfolder, with no --root and with an empty one (an unset ${CLAUDE_PROJECT_DIR}).
    let prefixes: [&[&str]; 2] = [&[], &["--root", ""]];
    for prefix in prefixes {
        let args: Vec<&str> = prefix.iter().chain(changed.iter()).copied().collect();
        let answer = hook_json(&run_in(&sub, &home, &args, Some(&event)));
        let context = answer["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap_or_else(|| panic!("{answer}"));
        assert!(context.contains("session start is blocked"), "{context}");
        assert!(!context.contains("not in the AGENTS.md places block"), "{context}");
        assert!(!context.contains("no `## places` block"), "{context}");
    }

    // A root without a places block blocks the edit and says why.
    fs::write(project.join("AGENTS.md"), "# Game\n").unwrap();
    let answer = hook_json(&run_in(&sub, &home, &changed, Some(&event)));
    assert_eq!(answer["decision"], "block", "{answer}");
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("has no `## places` block"), "{reason}");
    assert!(reason.contains(&project.join("AGENTS.md").display().to_string()) || reason.contains("game/AGENTS.md"), "{reason}");
}

#[test]
fn hook_says_once_that_a_check_cannot_run() {
    if !rblx_harness::gates::bundled_tool("lute").is_file() {
        println!("UNRUN|the hook's rules need tools/bin/lute");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let project = tmp.path().join("game");
    let cache = home.join(".cache/harness");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("api_globals.luau"), r#"return { services = { "ReplicatedStorage" } }"#).unwrap();
    fs::write(project.join("manifest.json"), r#"{"schema":1}"#).unwrap();
    // The block maps another place, so the rules run and the language server cannot.
    fs::write(project.join("AGENTS.md"), "# Game\n\n## places\n\nOther|7\n").unwrap();
    let studio = guard_studio(
        &tmp.path().join("studio.json"),
        json!([{"path": "ReplicatedStorage/Shop", "class": "ModuleScript", "source": "return tick()\n"}]),
    );
    let hook = |session: &str, cmd: &str| {
        let event = json!({"hook_event_name": "PostToolUse", "session_id": session,
            "tool_name": "mcp__Roblox_Studio__multi_edit",
            "tool_input": {"file_path": "game.ReplicatedStorage.Shop", "studio_id": "fake",
                           "datamodel_type": "Edit", "edits": []}})
        .to_string();
        let args = ["check", "studio", "--changed", "--studio-id", "fake", "--mcp-cmd", cmd];
        hook_json(&run_in(&project, &home, &args, Some(&event)))
    };
    let said = |answer: &Value| {
        answer["hookSpecificOutput"]["additionalContext"].as_str().unwrap_or("").to_string()
    };

    // Studio does not answer: the first edit says so, later ones return nothing.
    let first = hook("one", "/usr/bin/false");
    assert!(said(&first).contains("harness check studio unavailable: "), "{first}");
    assert!(said(&first).contains("Later edits in this session go unchecked"), "{first}");
    assert!(first.get("decision").is_none(), "{first}");
    assert_eq!(hook("one", "/usr/bin/false"), json!({}));
    assert!(said(&hook("two", "/usr/bin/false")).contains("unavailable"));

    // Studio answers again. The next edit still returns at once and has the check tried again
    // beside it; a recheck is due again once the last one is a minute old.
    let memory = |session: &str| {
        fs::read_dir(cache.join("hook"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|path| {
                let key = format!("{}\n{session}", project.canonicalize().unwrap().display());
                let name = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(key.as_bytes()));
                path.file_stem().unwrap().to_string_lossy() == name[..16]
            })
            .unwrap()
    };
    let path = memory("one");
    let state = || -> Value { serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap_or_default() };
    let mut waited = state();
    waited["stopped"] = json!(0);
    fs::write(&path, waited.to_string()).unwrap();
    assert_eq!(hook("one", &studio), json!({}));
    let start = std::time::Instant::now();
    while !state()["stopped"].is_null() || state()["returned"].is_null() {
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "{}", state());
        std::thread::sleep(std::time::Duration::from_millis(100));
    }

    // The check runs again: new errors block each time, the missing half is named once.
    let third = hook("one", &studio);
    assert_eq!(third["decision"], "block", "{third}");
    assert!(said(&third).contains("BC8"), "{third}");
    assert!(said(&third).contains("lsp unavailable: "), "{third}");
    let fourth = hook("one", &studio);
    assert_eq!(fourth["decision"], "block", "{fourth}");
    assert!(said(&fourth).contains("BC8"), "{fourth}");
    assert!(!said(&fourth).contains("lsp unavailable"), "{fourth}");
    let kept = fs::read_to_string(&path).unwrap();
    assert!(!kept.contains("tick") && !kept.contains("Shop"), "{kept}");
}

#[test]
fn setup_installs_rooted_hooks_the_spill_guard_and_the_studio_drive_hook() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    #[cfg(unix)]
    std::os::unix::fs::symlink(SOURCE, root.join("rblx-harness")).unwrap();
    fs::write(root.join("manifest.json"), r#"{"places":["Lobby"],"assets":[]}"#).unwrap();
    let setup = || {
        let out = Command::new(BIN)
            .arg("--root")
            .arg(root)
            .args(["setup", "--project", root.to_str().unwrap(), "--from-state"])
            .env("RBLX_HARNESS_TESTING", "1")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out));
    };
    setup();
    let settings = fs::read_to_string(root.join(".claude/settings.json")).unwrap();
    let doc: Value = serde_json::from_str(&settings).unwrap();
    let commands = |event: &str, matcher: Option<&str>| -> Vec<String> {
        doc["hooks"][event]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| matcher.is_none_or(|m| e["matcher"] == m))
            .filter_map(|e| e["hooks"][0]["command"].as_str().map(str::to_string))
            .collect()
    };
    let rooted = "--root \"${CLAUDE_PROJECT_DIR}\"";
    let edit = commands("PostToolUse", Some("^mcp__Roblox_Studio__multi_edit$"));
    assert_eq!(edit.len(), 1, "{settings}");
    assert!(edit[0].ends_with(&format!("{rooted} check studio --changed")), "{edit:?}");
    for (event, words) in [
        ("SessionStart", "hook session-start"),
        ("SessionEnd", "hook coord"),
        ("SubagentStop", "hook coord"),
    ] {
        let ours: Vec<_> = commands(event, None)
            .into_iter()
            .filter(|c| c.ends_with(words))
            .collect();
        assert_eq!(ours.len(), 1, "{event}: {settings}");
        assert!(ours[0].ends_with(&format!("{rooted} {words}")), "{ours:?}");
    }
    let read = commands("PreToolUse", Some("^mcp__Roblox_Studio__(script_read|multi_edit)$"));
    assert_eq!(read.len(), 1, "{settings}");
    assert!(read[0].ends_with(&format!("{rooted} hook spill-guard")), "{read:?}");
    let spill = commands(
        "PostToolUse",
        Some("^mcp__Roblox_Studio__(script_read|execute_luau|script_grep)$"),
    );
    assert_eq!(spill.len(), 1, "{settings}");
    let drive = commands("PreToolUse", None)
        .into_iter()
        .filter(|c| c.ends_with("hook drive"))
        .count();
    assert_eq!(drive, 1, "{settings}");
    let matcher = doc["hooks"]["PreToolUse"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["hooks"][0]["command"].as_str().unwrap().ends_with("hook drive"))
        .unwrap()["matcher"]
        .as_str()
        .unwrap()
        .to_string();
    let pattern = regex::Regex::new(&matcher).unwrap();
    for tool in ["start_stop_play", "user_keyboard_input", "user_mouse_input", "character_navigation"] {
        assert!(pattern.is_match(&format!("mcp__Roblox_Studio__{tool}")), "{matcher}");
    }
    for tool in ["script_read", "execute_luau", "screen_capture", "multi_edit"] {
        assert!(!pattern.is_match(&format!("mcp__Roblox_Studio__{tool}")), "{matcher}");
    }
    // Codex runs hooks without CLAUDE_PROJECT_DIR; its cleanup hook finds the root itself.
    let codex = fs::read_to_string(root.join(".codex/hooks.json")).unwrap();
    assert!(codex.contains("hook coord") && !codex.contains("CLAUDE_PROJECT_DIR"), "{codex}");
    // A rerun replaces the harness entries and leaves the file unchanged.
    setup();
    assert_eq!(settings, fs::read_to_string(root.join(".claude/settings.json")).unwrap());
}

// ---------------------------------------------------------------------------------------------
// MCP instructions, listing and version

#[test]
fn mcp_instruction_groups_match_the_tool_groups() {
    let drift = rblx_harness::docs::instruction_drift();
    assert!(drift.is_empty(), "{drift:#?}");
    let tmp = tempfile::tempdir().unwrap();
    let listing: Value =
        serde_json::from_slice(&run_in(tmp.path(), tmp.path(), &["mcp", "--list"], None).stdout)
            .unwrap();
    let instructions = listing["instructions"].as_str().unwrap();
    assert!(
        instructions.contains("returns a separate copy that may predate your last edit"),
        "{instructions}"
    );
    assert!(!instructions.contains("fresh module copy"), "{instructions}");
}

#[test]
fn harness_version_and_mcp_list_report_the_build_and_tools() {
    let tmp = tempfile::tempdir().unwrap();
    let version = run_in(tmp.path(), tmp.path(), &["--version"], None);
    assert!(version.status.success(), "{}", text(&version));
    let line = String::from_utf8(version.stdout).unwrap();
    let stamp = regex::Regex::new(
        r"^harness \d+\.\d+\.\d+ \(([0-9a-f]{12}(\+dirty)?|unknown), built \d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ\)\n$",
    )
    .unwrap();
    assert!(stamp.is_match(&line), "{line}");

    let out = run_in(tmp.path(), tmp.path(), &["mcp", "--list"], None);
    assert!(out.status.success(), "{}", text(&out));
    let listing: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(listing["server"]["build"], line.trim(), "{listing}");
    let listed = mcp::list_tools(tmp.path(), tmp.path());
    let names = |tools: &Value| -> Vec<String> {
        let mut names: Vec<String> = tools
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(&listing["tools"]), names(&listed["tools"]));
    assert_eq!(listing["instructions"], listed["instructions"]);
    for tool in listing["tools"].as_array().unwrap() {
        let served = listed["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == tool["name"])
            .unwrap();
        assert_eq!(tool["outputSchema"], served["outputSchema"], "{}", tool["name"]);
        assert_eq!(tool["inputSchema"], served["inputSchema"], "{}", tool["name"]);
        assert!(tool["description"].as_str().unwrap().starts_with("Use "));
    }
}

// ---------------------------------------------------------------------------------------------
// MCP output schemas

/// Errors from checking `value` against `schema`, resolving `$ref` in `root`. Covers the
/// keywords schemars emits; annotation keywords are ignored.
fn schema_errors(schema: &Value, value: &Value, root: &Value, at: &str) -> Vec<String> {
    let mut errors = Vec::new();
    if schema == &json!(true) || schema.as_object().is_some_and(|o| o.is_empty()) {
        return errors;
    }
    if schema == &json!(false) {
        return vec![format!("{at}: no value is allowed")];
    }
    if let Some(reference) = schema["$ref"].as_str() {
        let pointer = reference.trim_start_matches('#');
        match root.pointer(pointer) {
            Some(target) => errors.extend(schema_errors(target, value, root, at)),
            None => errors.push(format!("{at}: unresolved $ref {reference}")),
        }
    }
    if let Some(types) = schema.get("type") {
        let allowed: Vec<&str> = match types {
            Value::String(t) => vec![t.as_str()],
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        let matches = |t: &str| match t {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            "number" => value.is_number(),
            "integer" => value.is_i64() || value.is_u64(),
            _ => false,
        };
        if !allowed.iter().any(|t| matches(t)) {
            errors.push(format!("{at}: {value} is not {allowed:?}"));
            return errors;
        }
    }
    if let Some(options) = schema["enum"].as_array() {
        if !options.contains(value) {
            errors.push(format!("{at}: {value} is not one of {options:?}"));
        }
    }
    if let Some(expected) = schema.get("const") {
        if expected != value {
            errors.push(format!("{at}: {value} is not {expected}"));
        }
    }
    for (key, min) in [("minimum", true), ("maximum", false)] {
        if let (Some(bound), Some(number)) = (schema[key].as_f64(), value.as_f64()) {
            if (min && number < bound) || (!min && number > bound) {
                errors.push(format!("{at}: {number} breaks {key} {bound}"));
            }
        }
    }
    if let Some(all) = schema["allOf"].as_array() {
        for part in all {
            errors.extend(schema_errors(part, value, root, at));
        }
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema[key].as_array() {
            let passing = options
                .iter()
                .filter(|o| schema_errors(o, value, root, at).is_empty())
                .count();
            if passing == 0 || (key == "oneOf" && passing > 1) {
                errors.push(format!("{at}: {passing} of the {key} options match"));
            }
        }
    }
    if let Some(object) = value.as_object() {
        for name in schema["required"].as_array().into_iter().flatten() {
            let name = name.as_str().unwrap();
            if !object.contains_key(name) {
                errors.push(format!("{at}: {name} is required"));
            }
        }
        let properties = schema["properties"].as_object();
        for (name, item) in object {
            let path = format!("{at}.{name}");
            match properties.and_then(|p| p.get(name)) {
                Some(sub) => errors.extend(schema_errors(sub, item, root, &path)),
                None => match schema.get("additionalProperties") {
                    Some(Value::Bool(false)) => errors.push(format!("{path}: not allowed")),
                    Some(sub) if sub.is_object() => {
                        errors.extend(schema_errors(sub, item, root, &path))
                    }
                    _ => {}
                },
            }
        }
    }
    if let (Some(items), Some(array)) = (schema.get("items"), value.as_array()) {
        for (index, item) in array.iter().enumerate() {
            errors.extend(schema_errors(items, item, root, &format!("{at}[{index}]")));
        }
    }
    errors
}

#[test]
fn mcp_tool_output_schemas_validate_structured_results() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("project");
    git::init(&root);
    fs::create_dir_all(home.join(".cache/harness")).unwrap();
    fs::write(
        root.join("manifest.json"),
        json!({"schema": 1, "places": ["Lobby"], "assets": [],
               "services": "shared: Inventory", "controllers": "Lobby: Movement"})
        .to_string(),
    )
    .unwrap();
    fs::copy(
        Path::new(SOURCE).join("tests/mcp/fixtures/results.log"),
        root.join("results.log"),
    )
    .unwrap();
    fs::copy(
        Path::new(SOURCE).join("tests/mcp/fixtures/API-Dump.json"),
        home.join(".cache/harness/API-Dump.json"),
    )
    .unwrap();
    fs::write(
        root.join("console.log"),
        "[Error] Bad inventory\nStack Begin\nScript 'ServerScriptService.Shop', Line 12 - function buy\nStack End\n",
    )
    .unwrap();
    git::commit_all(&root, "fixture");

    let listed = mcp::list_tools(&root, &home);
    let tools = listed["tools"].as_array().unwrap();
    for tool in tools {
        let schema = &tool["outputSchema"];
        assert_eq!(schema["type"], "object", "{}: {schema}", tool["name"]);
        // Every $ref resolves inside its own schema.
        let text = schema.to_string();
        for reference in regex::Regex::new(r##""\$ref":"(#[^"]*)""##)
            .unwrap()
            .captures_iter(&text)
        {
            let pointer = reference[1].trim_start_matches('#');
            assert!(schema.pointer(pointer).is_some(), "{}: {}", tool["name"], &reference[1]);
        }
    }
    let calls = [
        ("project_inspect", json!({})),
        ("api_access", json!({"class_name": "SmokeChild", "member": "Locked Value/Mode"})),
        ("test_decode", json!({"path": "results.log", "side": "SERVER", "script": "Stock", "run": "pass"})),
        ("debug_console", json!({"path": "console.log"})),
    ];
    for (name, arguments) in calls {
        let result = mcp::call_env(&root, &home, &[("RBLX_HARNESS_TESTING", "1")], name, arguments);
        assert_ne!(result["isError"], true, "{name}: {result}");
        let structured = &result["structuredContent"];
        assert!(structured.is_object(), "{name}: {result}");
        let schema = &tools.iter().find(|t| t["name"] == name).unwrap()["outputSchema"];
        let errors = schema_errors(schema, structured, schema, name);
        assert!(errors.is_empty(), "{name}: {errors:#?}");
        if name == "project_inspect" {
            assert_eq!(structured["git"], true, "{structured}");
        }
    }
    // The checker rejects what breaks a schema.
    let schema = json!({"type": "object", "required": ["a"],
        "properties": {"a": {"type": "integer", "minimum": 0}}});
    assert!(!schema_errors(&schema, &json!({"a": -1}), &schema, "x").is_empty());
    assert!(!schema_errors(&schema, &json!({}), &schema, "x").is_empty());
}

// ---------------------------------------------------------------------------------------------
// Spill guard

#[test]
fn spill_guard_refuses_whole_reads_of_long_scripts_and_deletes_spills() {
    let tmp = tempfile::tempdir().unwrap();
    let script = |lines: usize| -> String {
        (1..=lines).map(|i| format!("local x{i} = {i}\n")).collect()
    };
    let (long, middle) = (script(1500), script(600));
    let cmd = guard_studio(
        &tmp.path().join("studio.json"),
        json!([
            {"path": "ServerScriptService/Services/Middle", "class": "ModuleScript", "source": middle},
            {"path": "ServerScriptService/Services/Blob", "class": "ModuleScript",
             "source": format!("return \"{}\"\n", "x".repeat(30_000))},
            {"path": "ServerScriptService/Services/Long", "class": "ModuleScript", "source": long},
            {"path": "ServerScriptService/Services/Short", "class": "ModuleScript", "source": "return 1\n"},
        ]),
    );
    let guard = |event: &Value| {
        hook_json(&run_in(
            tmp.path(),
            tmp.path(),
            &["hook", "spill-guard", "--mcp-cmd", &cmd],
            Some(&event.to_string()),
        ))
    };
    let read = |file: &str, input: Value| {
        let mut tool_input = json!({"target_file": file, "datamodel_type": "Edit", "studio_id": "fake"});
        for (k, v) in input.as_object().unwrap() {
            tool_input[k] = v.clone();
        }
        json!({"hook_event_name": "PreToolUse", "tool_name": "mcp__Roblox_Studio__script_read",
               "tool_input": tool_input})
    };
    let denied = guard(&read("game.ServerScriptService.Services.Long", json!({})));
    let output = &denied["hookSpecificOutput"];
    assert_eq!(output["permissionDecision"], "deny", "{denied}");
    let reason = output["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.contains("has 1500 lines") && reason.contains("start_line_one_indexed"), "{reason}");
    assert!(reason.contains("at most 24000 characters"), "{reason}");
    assert!(!reason.contains("local x1"), "{reason}");
    // The size of the text decides: 600 short lines fit whole, and a range too large does not.
    // The refusal names the lines that fit, and that read passes.
    assert_eq!(guard(&read("game.ServerScriptService.Services.Middle", json!({}))), json!({}));
    let range = |first: u64, last: u64| {
        json!({"should_read_entire_file": false, "start_line_one_indexed": first,
               "end_line_one_indexed_inclusive": last})
    };
    let long = "game.ServerScriptService.Services.Long";
    assert_eq!(guard(&read(long, range(1, 200))), json!({}));
    let denied = guard(&read(long, range(2, 1500)));
    let reason = denied["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.starts_with("Lines 2 to 1500 of"), "{reason}");
    let fits = reason.split("Lines 2 to ").nth(2).and_then(|rest| rest.split(' ').next());
    let fits: u64 = fits.unwrap().parse().unwrap();
    assert!((1000..1500).contains(&fits), "{reason}");
    assert_eq!(guard(&read(long, range(2, fits))), json!({}));
    assert_ne!(guard(&read(long, range(2, fits + 1))), json!({}));
    let blob = guard(&read("game.ServerScriptService.Services.Blob", range(1, 1)));
    let reason = blob["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.contains("Line 1 alone is longer"), "{reason}");
    assert_eq!(guard(&read("game.ServerScriptService.Services.Short", json!({}))), json!({}));

    // After the call: spill files of the Studio text tools go; other files stay.
    let transcript = tmp.path().join("project/session-1.jsonl");
    let results = tmp.path().join("project/session-1/tool-results");
    fs::create_dir_all(&results).unwrap();
    fs::write(&transcript, "").unwrap();
    let spill = results.join("mcp-Roblox_Studio-script_read-1797109353423-ehwl7g.txt");
    let grep = results.join("mcp-Roblox_Studio-script_grep-1797109353424-aaaaaa.txt");
    let other = results.join("mcp-rblx_harness-lsp_symbols-1796498490025-n1i1zp.txt");
    for file in [&spill, &grep, &other] {
        fs::write(file, "1→local x1 = 1\n").unwrap();
    }
    let response = format!(
        "Error: result (35,728 characters) exceeds maximum allowed tokens. Output has been saved to {}.",
        spill.display()
    );
    let post = |tool: &str, response: &str| {
        json!({"hook_event_name": "PostToolUse", "tool_name": format!("mcp__Roblox_Studio__{tool}"),
               "transcript_path": transcript, "tool_input": {"studio_id": "fake"},
               "tool_response": [{"type": "text", "text": response}]})
    };
    let answer = guard(&post("script_read", &response));
    assert_eq!(answer["decision"], "block", "{answer}");
    let reason = answer["reason"].as_str().unwrap();
    assert!(reason.contains("Deleted 2 spill file(s)") && reason.contains("start_line_one_indexed"), "{reason}");
    assert!(!spill.exists() && !grep.exists(), "spill files remain");
    assert!(other.exists(), "an unrelated tool's file was deleted");
    // A small result with no spill passes; an oversized one is flagged without a file.
    assert_eq!(guard(&post("execute_luau", "ok")), json!({}));
    // The text is measured, not its JSON, so a result the guard let through is not flagged.
    assert_eq!(guard(&post("script_read", &"\"\n".repeat(11_000))), json!({}));
    let big = "x".repeat(30_000);
    let answer = guard(&post("execute_luau", &big));
    assert_eq!(answer["decision"], "block", "{answer}");
    // Other tools pass untouched.
    let mut edit = post("multi_edit", &big);
    edit["hook_event_name"] = json!("PostToolUse");
    assert_eq!(guard(&edit), json!({}));
}

// ---------------------------------------------------------------------------------------------
// Studio drive lease

#[test]
fn studio_drive_lease_lets_one_agent_drive_studio() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    git::init(&repo);
    git::commit_all(&repo, "init");
    let repo = repo.canonicalize().unwrap();
    let drive = |session: &str, tool: &str, input: Value| {
        let event = json!({"hook_event_name": "PreToolUse", "session_id": session,
            "cwd": repo, "tool_name": format!("mcp__Roblox_Studio__{tool}"), "tool_input": input});
        let out = run_in(
            &repo,
            tmp.path(),
            &["--root", repo.to_str().unwrap(), "hook", "drive"],
            Some(&event.to_string()),
        );
        hook_json(&out)
    };
    let denied = |answer: &Value| answer["hookSpecificOutput"]["permissionDecision"] == "deny";
    let play = json!({"is_start": true, "studio_id": "fake"});
    assert_eq!(drive("session-a", "start_stop_play", play.clone()), json!({}));
    let refused = drive("session-b", "user_keyboard_input", json!({}));
    assert!(denied(&refused), "{refused}");
    let reason = refused["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap();
    assert!(reason.contains("session-a") && reason.contains("driving Studio"), "{reason}");
    // The holder keeps driving; reads and edits are not driving.
    assert_eq!(drive("session-a", "user_mouse_input", json!({})), json!({}));
    assert_eq!(drive("session-b", "script_read", json!({})), json!({}));
    // A stop of play keeps the lease for a short grace, then the CLI sees it too.
    assert_eq!(
        drive("session-a", "start_stop_play", json!({"is_start": false})),
        json!({})
    );
    assert!(denied(&drive("session-b", "start_stop_play", play.clone())));
    let begin = run_in(
        &repo,
        tmp.path(),
        &["--root", repo.to_str().unwrap(), "coord", "begin", "--owner", "cli", "--drive"],
        None,
    );
    assert_eq!(begin.status.code(), Some(2), "{}", text(&begin));
    assert!(text(&begin).contains("\"busy\""), "{}", text(&begin));
    // Session end releases the lease.
    let end = json!({"hook_event_name": "SessionEnd", "session_id": "session-a", "cwd": repo});
    let out = run_in(&repo, tmp.path(), &["hook", "coord"], Some(&end.to_string()));
    assert_eq!(hook_json(&out), json!({}));
    assert_eq!(drive("session-b", "start_stop_play", play), json!({}));
    assert!(denied(&drive("session-a", "user_keyboard_input", json!({}))));
}

// ---------------------------------------------------------------------------------------------
// API notes, units, house entries and behavior topics

fn api(home: &Path, root: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .env("HOME", home)
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

fn records(out: &Output) -> Vec<Value> {
    assert!(out.status.success(), "{}", text(out));
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.starts_with('{'))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn api_notes_notreplicated_tags_units_house_entries_and_the_logservice_topic() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cache = home.join(".cache/harness");
    let classes_dir = cache.join("creator-docs/content/en-us/reference/engine/classes");
    fs::create_dir_all(&classes_dir).unwrap();
    // A dump with every overlay key plus the classes the checks below read.
    let overlay = fs::read_to_string(Path::new(SOURCE).join("tools/api_dump/house_overlay.txt")).unwrap();
    let keys: Vec<(String, Option<String>)> = overlay
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let key = l.split_once('|').expect("overlay lines are key|text").0.trim();
            match key.split_once([':', '.']) {
                Some((class, member)) => (class.to_string(), Some(member.to_string())),
                None => (key.to_string(), None),
            }
        })
        .collect();
    assert!(keys.len() >= 22, "{keys:?}");
    let mut classes: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
    for (class, member) in &keys {
        let members = classes.entry(class.clone()).or_default();
        if let Some(member) = member {
            let tags = if ["Health", "Team", "Transform"].contains(&member.as_str()) {
                json!(["NotReplicated"])
            } else {
                json!([])
            };
            members.push(json!({"Name": member, "MemberType": "Property", "Tags": tags,
                "Security": {"Read": "None", "Write": "None"}}));
        }
    }
    classes.entry("Stats".into()).or_default().push(json!({"Name": "DataSendKbps",
        "MemberType": "Property", "Tags": ["ReadOnly", "NotReplicated"],
        "Security": {"Read": "None", "Write": "None"}}));
    let dump = json!({"Version": 1, "Enums": [], "Classes": classes.iter().map(|(name, members)| {
        let tags = if name == "Camera" { json!(["NotReplicated"]) } else { json!([]) };
        json!({"Name": name, "Superclass": "<<<ROOT>>>", "Tags": tags, "Members": members})
    }).collect::<Vec<_>>()});
    fs::write(cache.join("API-Dump.json"), dump.to_string()).unwrap();
    fs::write(
        classes_dir.join("Stats.yaml"),
        "name: Stats\nsummary: Engine statistics.\nproperties:\n  - name: Stats.DataSendKbps\n    summary: |\n      Data sent by the client.\n    description: |\n      Describes roughly how much data is being sent by the client, in kilobytes per second.\n",
    )
    .unwrap();

    // Every overlay entry loads: the legacy class view marks it `house`.
    for (class, member) in &keys {
        let out = api(home, tmp.path(), &["api", "class", class]);
        let listing = String::from_utf8_lossy(&out.stdout);
        let line = match member {
            None => listing.lines().next().unwrap_or("").to_string(),
            Some(member) => listing
                .lines()
                .find(|l| l.split('|').next().unwrap_or("").ends_with(&format!(".{member}")))
                .unwrap_or("")
                .to_string(),
        };
        assert!(line.contains("house: "), "{class} {member:?}: {listing}");
    }
    assert_eq!(api(home, tmp.path(), &["api", "--check-overlay"]).status.code(), Some(0));

    // Inventory gives units from the docs and notes the NotReplicated tag.
    let inventory = records(&api(home, tmp.path(), &["api", "inventory", "Stats", "--json"]));
    let send = inventory.iter().find(|r| r["member"] == "DataSendKbps").unwrap();
    assert_eq!(send["unit"], "kilobytes per second", "{send}");
    assert!(send["notes"][0].as_str().unwrap().contains("not proof"), "{send}");
    let camera = records(&api(home, tmp.path(), &["api", "access", "Camera", "--json"]));
    assert!(camera[0]["classes"][0]["notes"][0].as_str().unwrap().contains("NotReplicated"), "{camera:?}");
    assert!(camera[0]["classes"][0]["house"].as_str().unwrap().contains("own camera"), "{camera:?}");

    // api_access carries the house note beside the tag note.
    let result = mcp::call(tmp.path(), home, "api_access", json!({"class_name": "Humanoid", "member": "Health", "context": true}));
    let member = &result["structuredContent"]["records"][1];
    assert!(member["house"].as_str().unwrap().contains("Replicates to every client"), "{member}");
    assert!(member["notes"][0].as_str().unwrap().contains("NotReplicated"), "{member}");

    // The LogService behavior topic answers by topic and by API.
    for query in ["logservice", "LogService.MessageOut"] {
        let rows = records(&api(home, tmp.path(), &["api", "behavior", query, "--json"]));
        assert!(rows.iter().any(|r| r["id"] == "logservice-history-and-capture"), "{query}: {rows:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// Workspace symbols by script name, and line counts

struct Broker {
    child: Option<Child>,
    socket: PathBuf,
}

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = send(&self.socket, &json!({"op": "stop"}), Duration::from_secs(10));
        if let Some(mut child) = self.child.take() {
            let start = Instant::now();
            while child.try_wait().unwrap().is_none() && start.elapsed() < Duration::from_secs(15) {
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
        }
    }
}

fn plugin_tree(scripts: &[(&str, &str, &str)]) -> Value {
    fn insert(node: &mut Value, segments: &[&str], prefix: &str, class: &str) {
        let name = segments[0];
        let path = if prefix.is_empty() { name.to_string() } else { format!("{prefix}/{name}") };
        let children = node["Children"].as_array_mut().unwrap();
        let index = match children.iter().position(|c| c["Name"] == name) {
            Some(i) => i,
            None => {
                let leaf = segments.len() == 1;
                let class_name = if leaf { class } else if prefix.is_empty() { name } else { "Folder" };
                children.push(json!({"Name": name, "ClassName": class_name,
                    "FilePaths": if leaf { json!([format!("studio/{path}.luau")]) } else { json!([]) },
                    "Children": []}));
                children.len() - 1
            }
        };
        if segments.len() > 1 {
            insert(&mut children[index], &segments[1..], &path, class);
        }
    }
    let mut root = json!({"Name": "Game", "ClassName": "DataModel", "FilePaths": [], "Children": []});
    for (path, class, _) in scripts {
        let segments: Vec<&str> = path.split('/').collect();
        insert(&mut root, &segments, "", class);
    }
    json!({"tree": root})
}

#[test]
fn lsp_symbols_finds_scripts_by_name_and_project_inspect_counts_lines() {
    if !SUPPORTED {
        println!("UNRUN|the custom luau-lsp build exists only for macOS arm64");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().to_path_buf();
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let lsp = bin.join("luau-lsp");
    fs::copy(Path::new(SOURCE).join("tools/luau-lsp/luau-lsp"), &lsp).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&lsp, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let project = home.join("p");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join(".roblox"), "").unwrap();
    fs::write(project.join("manifest.json"), r#"{"schema":1,"places":["Fixture"],"assets":[]}"#).unwrap();
    fs::write(project.join("AGENTS.md"), format!("## places\n\nFixture|{PLACE}\n")).unwrap();
    let scripts = [
        ("ReplicatedStorage/Movement", "ModuleScript", "--!strict\nlocal m = {}\nlocal function clamp(dt: number): number\n\treturn dt\nend\nm.clamp = clamp\nreturn m\n"),
        ("ServerScriptService/Services/Combat", "ModuleScript", "--!strict\nlocal m = {}\nreturn m\n"),
    ];
    let state = home.join("studio.json");
    fs::write(&state, json!({"place_id": PLACE, "scripts": scripts.iter()
        .map(|(path, class, source)| json!({"path": path, "class": class, "source": source}))
        .collect::<Vec<_>>()}).to_string()).unwrap();
    let wrapper = home.join("studio.sh");
    fs::write(&wrapper, format!("#!/bin/sh\nexec /usr/bin/python3 '{}' '{}'\n",
        Path::new(SOURCE).join("tests/fixtures/lsp/fake_studio.py").display(), state.display())).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let socket = BrokerFiles::new(&home, &project).unwrap().socket;
    let child = Command::new(BIN)
        .env("HOME", &home)
        .env("ROBLOX_STUDIO_MCP", &wrapper)
        .env_remove("RBLX_HARNESS_TESTING")
        .arg("--root")
        .arg(&project)
        .args(["lsp", "serve", "--idle-seconds", "120"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _broker = Broker { child: Some(child), socket: socket.clone() };
    let start = Instant::now();
    while send(&socket, &json!({"op": "ping"}), Duration::from_secs(5)).is_err() {
        assert!(start.elapsed() < Duration::from_secs(30), "broker did not answer");
        std::thread::sleep(Duration::from_millis(100));
    }
    let place_port = port(PLACE);
    while probe_info(place_port, Duration::from_millis(300)).is_none() {
        assert!(start.elapsed() < Duration::from_secs(50), "server never listened");
        std::thread::sleep(Duration::from_millis(100));
    }
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(plugin_tree(&scripts).to_string().as_bytes()).unwrap();
    let response = reqwest::blocking::Client::new()
        .post(format!("http://127.0.0.1:{place_port}/full"))
        .header("Content-Type", "application/json")
        .header("Content-Encoding", "gzip")
        .header("X-Luau-LSP-Client", "fake-plugin")
        .body(gz.finish().unwrap())
        .send()
        .unwrap();
    assert!(response.status().is_success());

    let query = |args: Value| {
        send(&socket, &json!({"op": "query", "tool": "symbols", "args": args}), Duration::from_secs(120))
            .unwrap_or_else(|e| panic!("{e:#}"))
    };
    // The script's own name finds it, although no declaration carries that name.
    let found = query(json!({"kind": "workspace", "query": "movement"}));
    let rows = found["items"].as_array().unwrap();
    let row = rows.iter().find(|r| r["path"] == "ReplicatedStorage/Movement").unwrap_or_else(|| panic!("{found}"));
    assert_eq!((row["kind"].as_str(), row["line"].as_u64(), row["lines"].as_u64()), (Some("module"), Some(1), Some(7)), "{row}");
    // Declarations still answer, and an empty query adds no script rows.
    // The server indexes declarations once it has checked the scripts.
    send(&socket, &json!({"op": "query", "tool": "diagnostics", "args": {}}), Duration::from_secs(120)).unwrap();
    let clamp = query(json!({"kind": "workspace", "query": "clamp"}));
    assert!(clamp["items"].as_array().unwrap().iter().any(|r| r["name"] == "clamp" && r.get("lines").is_none()), "{clamp}");
    let all = query(json!({"kind": "workspace", "query": ""}));
    assert!(!all["items"].as_array().unwrap().iter().any(|r| r.get("lines").is_some()), "{all}");

    // project_inspect lists each script with its line count and, when asked, its symbols.
    let studio_mcp = wrapper.to_str().unwrap();
    let envs = [("ROBLOX_STUDIO_MCP", studio_mcp), ("RBLX_HARNESS_TESTING", "1")];
    let inspect = |args: Value| {
        let result = mcp::call_env(&project, &home, &envs, "project_inspect", args);
        assert!(result["structuredContent"].to_string().chars().count() <= 12_000, "a page is too long");
        result
    };
    let result = inspect(json!({"place": "Fixture"}));
    let studio = &result["structuredContent"]["studio"];
    assert_eq!(studio["status"], "connected", "{result}");
    let movement = json!({"path": "ReplicatedStorage/Movement", "lines": 7});
    let combat = json!({"path": "ServerScriptService/Services/Combat", "lines": 3});
    assert_eq!(studio["scripts"], json!([movement, combat]), "{studio}");
    assert!(studio.get("next_cursor").is_none(), "{studio}");
    let result = inspect(json!({"place": "Fixture", "root": "ReplicatedStorage", "symbols": true}));
    let scripts = &result["structuredContent"]["studio"]["scripts"];
    assert_eq!(scripts.as_array().unwrap().len(), 1, "{result}");
    assert_eq!(scripts[0]["symbols"], json!(["m", "clamp"]), "{result}");

    // A large place pages, by whole rows, and leaves vendored code to a root inside it.
    let mut place: Value = serde_json::from_str(&fs::read_to_string(&state).unwrap()).unwrap();
    let rows = place["scripts"].as_array_mut().unwrap();
    for i in 0..400 {
        rows.push(json!({"path": format!("ServerScriptService/Modules/Generated/Module{i:03}"),
                         "class": "ModuleScript", "source": "return {}\n"}));
    }
    for name in ["_Index/signal/Signal", "Cmdr/Shared/Util"] {
        rows.push(json!({"path": format!("ReplicatedStorage/Packages/{name}"),
                         "class": "ModuleScript", "source": "return {}\n"}));
    }
    fs::write(&state, place.to_string()).unwrap();
    let (mut paths, mut cursor, mut pages) = (Vec::new(), Value::Null, 0);
    loop {
        let result = inspect(json!({"place": "Fixture", "cursor": cursor}));
        let studio = &result["structuredContent"]["studio"];
        assert_eq!((&studio["total"], &studio["vendored_skipped"]), (&json!(402), &json!(2)), "{studio}");
        paths.extend(studio["scripts"].as_array().unwrap().iter().map(|s| s["path"].to_string()));
        cursor = studio["next_cursor"].clone();
        pages += 1;
        if cursor.is_null() {
            break;
        }
    }
    assert!(pages > 1, "{pages} pages");
    assert_eq!(paths.len(), 402);
    paths.dedup();
    assert_eq!(paths.len(), 402, "pages overlap");
    for (root, path) in [
        ("ReplicatedStorage/Packages/_Index", "ReplicatedStorage/Packages/_Index/signal/Signal"),
        ("ReplicatedStorage.Packages.Cmdr", "ReplicatedStorage/Packages/Cmdr/Shared/Util"),
    ] {
        let result = inspect(json!({"place": "Fixture", "root": root}));
        let rows = &result["structuredContent"]["studio"]["scripts"];
        assert_eq!(*rows, json!([{"path": path, "lines": 1}]), "{result}");
    }
    let absent = inspect(json!({"place": "Fixture", "root": "ServerStorage"}));
    assert_eq!(absent["structuredContent"]["studio"]["status"], "not-found", "{absent}");
    let placeless = inspect(json!({"symbols": true}));
    assert_eq!(placeless["isError"], true, "{placeless}");
}

// ---------------------------------------------------------------------------------------------
// Doc links

#[test]
fn check_project_reports_broken_doc_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::create_dir_all(root.join(".notes")).unwrap();
    fs::write(root.join("docs/plan.md"), "# Plan\n\n## Step two: build\n\n## Step two: build\n\n## The `spill` guard\n\n<a name=\"group-heartbeat\"></a>\n").unwrap();
    fs::write(root.join(".notes/hidden.md"), "[gone](nowhere.md)\n").unwrap();
    fs::write(
        root.join("README.md"),
        "# Game\n\n\
         [plan](docs/plan.md) and [step](docs/plan.md#step-two-build) and [again](docs/plan.md#step-two-build-1) [code](docs/plan.md#the-spill-guard) [html](docs/plan.md#group-heartbeat)\n\
         [missing](docs/missing.md)\n\
         [bad anchor](docs/plan.md#step-three)\n\
         [local](#game) [local bad](#nothing)\n\
         [web](https://example.com/x.md) `[code](absent.md)`\n\
         ```\n[fenced](absent.md)\n```\n\
         [ref]: docs/also-missing.md\n",
    )
    .unwrap();
    let mut errors = rblx_harness::doc_links::check(&root);
    errors.sort();
    let mut expected = [
            "doc link: README.md:4 names docs/missing.md, which is absent",
            "doc link: README.md:5 names docs/plan.md#step-three, whose heading is absent",
            "doc link: README.md:6 names #nothing, whose heading is absent",
            "doc link: README.md:11 names docs/also-missing.md, which is absent",
        ];
    expected.sort();
    assert_eq!(errors, expected, "{errors:#?}");
    assert_eq!(rblx_harness::doc_links::anchor("Step two: build"), "step-two-build");
}

