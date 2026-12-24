use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

const AGENTS: &[&str] = &[
    "researcher",
    "optimizer",
    "reviewer",
    "debugger",
    "implementer",
];
const SKILLS: &[&str] = &[
    "rblx-writer",
    "rblx-gui",
    "rblx-debug",
    "rblx-optimize",
    "rblx-plan",
    "rblx-review",
    "rblx-test",
];
const ORDER: &[&str] = &["packages", "services", "controllers"];
const GB: &str = "<!-- BEGIN rblx-harness project guidance -->";
const GE: &str = "<!-- END rblx-harness project guidance -->";
const CB: &str = "<!-- BEGIN rblx-harness Claude Code import -->";
const CE: &str = "<!-- END rblx-harness Claude Code import -->";
const MCP_NAME: &str = "rblx_harness";
/// User-level MCP servers that harness projects keep switched off.
const BLOCKED_MCP: &[&str] = &["serena"];
fn harness() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors() {
            if ancestor.join("shared/CORE.md").is_file()
                && ancestor.join("openai/config/project.toml").is_file()
            {
                return ancestor.to_path_buf();
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for candidate in [cwd.join("rblx-harness"), cwd] {
            if candidate.join("shared/CORE.md").is_file()
                && candidate.join("openai/config/project.toml").is_file()
            {
                return candidate;
            }
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}
/// Newest modification among the checkout files a `harness` build embeds or compiles.
fn newest_source(checkout: &Path) -> Option<(std::time::SystemTime, PathBuf)> {
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut consider = |path: &Path| {
        if let Ok(modified) = fs::metadata(path).and_then(|m| m.modified()) {
            if newest.as_ref().is_none_or(|(t, _)| modified > *t) {
                newest = Some((modified, path.to_owned()));
            }
        }
    };
    consider(&checkout.join("Cargo.toml"));
    consider(&checkout.join("Cargo.lock"));
    for dir in ["src", "shared", "tools"] {
        let bin = checkout.join("tools/bin");
        for entry in WalkDir::new(checkout.join(dir))
            .into_iter()
            .filter_entry(|e| e.path() != bin)
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
        {
            consider(entry.path());
        }
    }
    newest
}

/// A report line when the installed binary predates the checkout's sources, with the install
/// command that refreshes it.
pub fn stale_binary(checkout: &Path, installed: &Path) -> Option<String> {
    let built = fs::metadata(installed).and_then(|m| m.modified()).ok()?;
    let (changed, file) = newest_source(checkout)?;
    (changed > built).then(|| {
        format!(
            "harness-binary|STALE|{} predates {}; run `{}/tools/cargo-clean.sh install --path {} --locked`",
            installed.display(),
            file.strip_prefix(checkout).unwrap_or(&file).display(),
            checkout.display(),
            checkout.display()
        )
    })
}

fn report_stale_binary(checkout: &Path) {
    if std::env::var("RBLX_HARNESS_TESTING").as_deref() == Ok("1") {
        return;
    }
    let name = format!("harness{}", std::env::consts::EXE_SUFFIX);
    let installed = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(&name))
            .find(|candidate| candidate.is_file())
    });
    if let Some(line) = installed.and_then(|bin| stale_binary(checkout, &bin)) {
        println!("{line}");
    }
}
fn text(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_default()
}
fn put(p: &Path, s: &str) -> Result<()> {
    if fs::read_to_string(p).ok().as_deref() == Some(s) {
        return Ok(());
    }
    if let Some(d) = p.parent() {
        fs::create_dir_all(d)?
    }
    fs::write(p, s).with_context(|| format!("cannot write {}", p.display()))
}
fn json_text(v: &Value) -> Result<String> {
    Ok(format!("{}\n", serde_json::to_string_pretty(v)?))
}
fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut pairs: Vec<_> = m.iter().collect();
            pairs.sort_by_key(|(k, _)| *k);
            Value::Object(
                pairs
                    .into_iter()
                    .map(|(k, v)| (k.clone(), sorted(v)))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        _ => v.clone(),
    }
}
fn put_json(p: &Path, v: &Value) -> Result<()> {
    put(p, &json_text(&sorted(v))?)
}
fn remove(p: &Path) -> Result<()> {
    if let Ok(m) = fs::symlink_metadata(p) {
        if m.is_dir() && !m.file_type().is_symlink() {
            fs::remove_dir_all(p)?
        } else {
            fs::remove_file(p)?
        }
    }
    Ok(())
}
fn rel(from: &Path, to: &Path) -> PathBuf {
    let a: Vec<_> = from.components().collect();
    let b: Vec<_> = to.components().collect();
    let n = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut r = PathBuf::new();
    for _ in n..a.len() {
        r.push("..")
    }
    for c in &b[n..] {
        r.push(c.as_os_str())
    }
    r
}
/// Links a harness skill folder into an agent host's skills folder, replacing an older link or
/// copy.
fn link(src: &Path, dst: &Path) -> Result<&'static str> {
    if !src.exists() {
        bail!("harness asset is absent: {}", src.display())
    }
    fs::create_dir_all(dst.parent().unwrap())?;
    if let Ok(m) = fs::symlink_metadata(dst) {
        if m.file_type().is_symlink() && fs::canonicalize(dst).ok() == fs::canonicalize(src).ok() {
            return Ok("exact");
        }
        remove(dst)?
    }
    let target = rel(dst.parent().unwrap(), src);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, dst)?;
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&target, dst)?;
    Ok("linked")
}
fn managed(p: &Path, begin: &str, end: &str, lines: &[String]) -> Result<()> {
    let mut s = text(p);
    if let (Some(a), Some(b)) = (s.find(begin), s.find(end)) {
        if b >= a {
            s = format!("{}{}", &s[..a], &s[b + end.len()..])
                .trim()
                .to_string()
        }
    }
    let block = format!("{}\n{}\n{}", begin, lines.join("\n"), end);
    put(
        p,
        &format!(
            "{}{}{}\n",
            s.trim(),
            if s.trim().is_empty() { "" } else { "\n\n" },
            block
        ),
    )
}
fn copy(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst.parent().unwrap())?;
    fs::copy(src, dst)?;
    let m = fs::metadata(src)?;
    fs::set_permissions(dst, m.permissions())?;
    filetime::set_file_times(
        dst,
        filetime::FileTime::from_last_access_time(&m),
        filetime::FileTime::from_last_modification_time(&m),
    )?;
    Ok(())
}
fn merge_claude(existing: &str, canonical: &str) -> Result<String> {
    let mut current: Value = if existing.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(existing).context("project Claude settings are malformed")?
    };
    let defaults: Value = serde_json::from_str(canonical)?;
    let obj = current
        .as_object_mut()
        .ok_or_else(|| anyhow!("Claude settings must contain an object"))?;
    let mut changed = false;
    for (key, value) in defaults
        .as_object()
        .ok_or_else(|| anyhow!("Claude settings must contain an object"))?
    {
        if let Some(def) = value.as_object() {
            let cur = obj.entry(key.clone()).or_insert_with(|| json!({}));
            let cm = cur
                .as_object_mut()
                .ok_or_else(|| anyhow!("project Claude settings {} must contain an object", key))?;
            for (name, item) in def {
                if !cm.contains_key(name) {
                    cm.insert(name.clone(), item.clone());
                    changed = true
                } else if let Some(items) = item.as_array() {
                    let a = cm.get_mut(name).unwrap().as_array_mut().ok_or_else(|| {
                        anyhow!(
                            "project Claude settings {}.{} must contain an array",
                            key,
                            name
                        )
                    })?;
                    for v in items {
                        if !a.contains(v) {
                            a.push(v.clone());
                            changed = true
                        }
                    }
                }
            }
        } else if let (Some(items), Some(a)) =
            (value.as_array(), obj.get_mut(key).and_then(Value::as_array_mut))
        {
            for v in items {
                if !a.contains(v) {
                    a.push(v.clone());
                    changed = true
                }
            }
        } else if !obj.contains_key(key) {
            obj.insert(key.clone(), value.clone());
            changed = true
        }
    }
    if changed {
        json_text(&current)
    } else {
        Ok(existing.to_owned())
    }
}
fn validate_mcp_slot(server: &Value, command: &str) -> Result<()> {
    let executable = server.get("command");
    let harness_command = executable.is_none_or(|value| {
        value.as_str().is_some_and(|name| {
            name == command
                || Path::new(name).file_stem().and_then(|s| s.to_str()) == Some("harness")
        })
    });
    let harness_args = server.get("args").is_none_or(|value| {
        value.as_array().is_some_and(|args| match args.as_slice() {
            [family] => family == "mcp",
            [flag, path, family] => flag == "--root" && path.is_string() && family == "mcp",
            _ => false,
        })
    });
    if !server.is_object()
        || server.get("url").is_some()
        || server.get("type").is_some_and(|v| v != "stdio")
        || !harness_command
        || !harness_args
    {
        bail!("MCP server name {MCP_NAME} is in use by a different launcher. Rename that entry before setup.");
    }
    Ok(())
}

fn merge_codex(existing: &str, canonical: &str, command: &str, args: &[&str]) -> Result<String> {
    let cur: toml::Table = toml::from_str(existing).context("project Codex config is malformed")?;
    let defs: toml::Table = toml::from_str(canonical)?;
    let mut add = Vec::new();
    for (k, v) in defs {
        if !k
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
            || !matches!(
                v,
                toml::Value::String(_) | toml::Value::Integer(_) | toml::Value::Boolean(_)
            )
        {
            bail!("harness defaults must use scalar top-level TOML keys")
        }
        if !cur.contains_key(&k) {
            add.push(format!("{} = {}", k, v))
        }
    }
    let merged = if add.is_empty() {
        existing.to_owned()
    } else {
        format!("{}\n\n{}", add.join("\n"), existing)
    };
    let servers = cur.get("mcp_servers");
    let blocked = BLOCKED_MCP.iter().all(|name| {
        servers
            .and_then(|v| v.get(*name))
            .and_then(|v| v.get("enabled"))
            .and_then(toml::Value::as_bool)
            == Some(false)
    });
    if let Some(server) = servers.and_then(|v| v.get(MCP_NAME)) {
        let server = serde_json::to_value(server)?;
        validate_mcp_slot(&server, command)?;
        if blocked && server["command"] == command && server["args"] == json!(args) {
            return Ok(merged);
        }
    }
    let mut doc: toml_edit::DocumentMut = merged.parse()?;
    let servers = doc
        .entry("mcp_servers")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_like_mut()
        .context("mcp_servers must contain a table")?;
    for name in BLOCKED_MCP {
        if !servers.contains_key(name) {
            servers.insert(name, toml_edit::Item::Table(toml_edit::Table::new()));
        }
        servers
            .get_mut(name)
            .and_then(toml_edit::Item::as_table_like_mut)
            .context("MCP server entry must contain a table")?
            .insert("enabled", toml_edit::value(false));
    }
    if !servers.contains_key(MCP_NAME) {
        servers.insert(MCP_NAME, toml_edit::Item::Table(toml_edit::Table::new()));
    }
    let server = servers
        .get_mut(MCP_NAME)
        .and_then(toml_edit::Item::as_table_like_mut)
        .context("MCP server entry must contain a table")?;
    server.insert("command", toml_edit::value(command));
    server.insert(
        "args",
        toml_edit::value(args.iter().copied().collect::<toml_edit::Array>()),
    );
    Ok(doc.to_string())
}

fn merge_claude_mcp(existing: &str, command: &str, args: &[&str]) -> Result<String> {
    let mut doc: Value = if existing.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(existing).context(".mcp.json is malformed")?
    };
    let servers = doc
        .as_object_mut()
        .context(".mcp.json must contain an object")?
        .entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("mcpServers must contain an object")?;
    let server = servers.entry(MCP_NAME).or_insert_with(|| json!({}));
    validate_mcp_slot(server, command)?;
    if server["command"] == command && server["args"] == json!(args) && server["type"] == "stdio" {
        return Ok(existing.to_owned());
    }
    server["type"] = json!("stdio");
    server["command"] = json!(command);
    server["args"] = json!(args);
    json_text(&doc)
}

/// The running executable, and the path a project's configuration names for it: itself, or the
/// project's own copy when Cargo built it.
fn executable_paths(project: &Path) -> Result<(PathBuf, PathBuf)> {
    let exe = std::env::current_exe()?.canonicalize()?;
    // Cargo keeps the profile lock beside its executable, including custom target dirs.
    let built = exe
        .parent()
        .is_some_and(|dir| dir.join(".cargo-lock").is_file() || dir.join(".fingerprint").is_dir());
    let named = if built {
        project
            .join(".agents/bin")
            .join(format!("harness{}", std::env::consts::EXE_SUFFIX))
    } else {
        exe.clone()
    };
    Ok((exe, named))
}

pub(crate) fn project_executable(project: &Path) -> Result<PathBuf> {
    let (exe, dest) = executable_paths(project)?;
    if exe == dest {
        return Ok(exe);
    }
    let bin = project.join(".agents/bin");
    require_project_path(project, &bin)?;
    fs::create_dir_all(&bin)?;
    let source = fs::metadata(&exe)?;
    if fs::symlink_metadata(&dest).is_ok_and(|m| {
        m.is_file() && m.len() == source.len() && m.modified().ok() == source.modified().ok()
    }) {
        return Ok(dest);
    }
    let temp = tempfile::tempdir_in(&bin)?;
    let staged = temp.path().join("harness");
    if fs::hard_link(&exe, &staged).is_err() {
        copy(&exe, &staged)?;
    }
    fs::rename(staged, &dest)?;
    Ok(dest)
}

fn require_project_path(project: &Path, path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(_) if ancestor.canonicalize()?.starts_with(project) => return Ok(()),
            Ok(_) => break,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        }
    }
    bail!(
        "{} resolves outside the project. Use a project-local path for MCP setup.",
        path.display()
    )
}

fn read_config(project: &Path, path: &Path) -> Result<String> {
    require_project_path(project, path)?;
    match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}
fn retired(handler: &Value, event: &str, claude: bool) -> bool {
    if handler["type"] != "command" {
        return false;
    }
    if claude {
        if handler["command"] != "python3" {
            return false;
        }
        let a = &handler["args"];
        return *a
            == json!([
                "-B",
                "${CLAUDE_PROJECT_DIR}/.roblox-harness/claude/hooks/adapter.py",
                "--host",
                "claude",
                "--event",
                event,
                "--hook-scope",
                "project"
            ])
            || *a
                == json!([
                    "-B",
                    "${CLAUDE_PROJECT_DIR}/shared/gates/harness_gate.py",
                    "--host",
                    "claude",
                    "--event",
                    event
                ]);
    }
    let suffix = format!("--host codex --event {} --hook-scope project", event);
    let mut known = Vec::new();
    for prefix in ["", "rblx-harness/"] {
        known.push(format!("PYTHONDONTWRITEBYTECODE=1 python3 \"$(git rev-parse --show-toplevel)/{}openai/hooks/adapter.py\" {}",prefix,suffix));
        known.push(format!("powershell.exe -NoProfile -Command \"$root = git rev-parse --show-toplevel; & py -3 -B (Join-Path $root '{}') {}\"",format!("{}openai/hooks/adapter.py",prefix).replace('/',"\\"),suffix));
    }
    let commands: Vec<_> = ["command", "commandWindows", "command_windows"]
        .iter()
        .filter_map(|k| handler.get(*k))
        .collect();
    !commands.is_empty()
        && commands
            .iter()
            .all(|v| v.as_str().map_or(false, |s| known.iter().any(|x| x == s)))
}
fn policy(entry: &Value) -> bool {
    let cmd = entry["hooks"][0]["command"].as_str().unwrap_or("");
    let Ok(args) = shell_words::split(cmd) else {
        return false;
    };
    if args.len() != 3
        || args[0] != "python3"
        || args[1] != "-B"
        || !args[2]
            .replace('\\', "/")
            .ends_with("/openai/hooks/command_policy.py")
    {
        return false;
    }
    let expected = json!({"matcher":"^Bash$","hooks":[{"type":"command","command":format!("python3 -B {}",sh_quote(&args[2])),"commandWindows":format!("py -3 -B \"{}\"",args[2].replace('"',"\\\"")),"timeout":5}]});
    *entry == expected
}
fn migrate_hooks(doc: &mut Value, claude: bool) -> Result<bool> {
    let obj = doc
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain an object"))?;
    let Some(hooks) = obj.get_mut("hooks") else {
        return Ok(false);
    };
    let hm = hooks
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain a hooks object"))?;
    let mut changed = false;
    let keys: Vec<_> = hm.keys().cloned().collect();
    for event in keys {
        let entries = hm[&event]
            .as_array()
            .ok_or_else(|| anyhow!("project hook entries must be arrays"))?
            .clone();
        let mut out = Vec::new();
        for mut entry in entries {
            if !claude && event == "PreToolUse" && policy(&entry) {
                changed = true;
                continue;
            }
            let hs = entry
                .get_mut("hooks")
                .and_then(Value::as_array_mut)
                .ok_or_else(|| anyhow!("project hook entry must contain a hooks array"))?;
            let before = hs.len();
            hs.retain(|h| !retired(h, &event, claude));
            changed |= before != hs.len();
            if !hs.is_empty() {
                out.push(entry)
            }
        }
        if out.is_empty() {
            hm.remove(&event);
        } else {
            hm.insert(event, Value::Array(out));
        }
    }
    if claude && hm.is_empty() && changed {
        obj.remove("hooks");
    }
    Ok(changed)
}
fn sh_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    if s.bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
    {
        return s.into();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}
/// Claude Code's project folder, expanded by the hook shell. Hooks pass it as `--root`.
const PROJECT_DIR: &str = "${CLAUDE_PROJECT_DIR}";
/// `exe --root ${CLAUDE_PROJECT_DIR} args…` for a Claude Code hook.
fn rooted(exe: &Path, args: &[&str]) -> Vec<String> {
    let mut argv = vec![
        exe.to_string_lossy().into_owned(),
        "--root".into(),
        PROJECT_DIR.into(),
    ];
    argv.extend(args.iter().map(|a| a.to_string()));
    argv
}
/// A hook argv without a leading `--root <dir>`.
fn unrooted(mut args: Vec<String>) -> Vec<String> {
    if args.len() >= 3 && args[1] == "--root" {
        args.drain(1..3);
    }
    args
}
fn hook_command(argv: &[String]) -> String {
    if cfg!(windows) {
        use base64::Engine;
        let expression = format!(
            "& {}",
            argv.iter()
                .map(|s| if s == PROJECT_DIR {
                    "$env:CLAUDE_PROJECT_DIR".to_string()
                } else {
                    format!("'{}'", s.replace('\'', "''"))
                })
                .collect::<Vec<_>>()
                .join(" ")
        );
        let bytes: Vec<u8> = expression
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        format!(
            "powershell.exe -NoProfile -EncodedCommand {}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        )
    } else {
        argv.iter()
            .map(|s| if s == PROJECT_DIR {
                format!("\"{PROJECT_DIR}\"")
            } else {
                sh_quote(s)
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}
/// The argv of a hook entry's first command, decoding the Windows PowerShell form.
fn hook_argv(entry: &Value) -> Option<Vec<String>> {
    let command = entry["hooks"][0]["command"].as_str()?;
    let mut args = shell_words::split(command).ok()?;
    if cfg!(windows)
        && args.len() == 4
        && args[..3] == ["powershell.exe", "-NoProfile", "-EncodedCommand"]
    {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&args[3])
            .ok()?;
        if bytes.len() % 2 != 0 {
            return None;
        }
        let words: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|x| u16::from_le_bytes([x[0], x[1]]))
            .collect();
        let expr = String::from_utf16(&words).ok()?;
        let re = regex::Regex::new(r"'((?:[^']|'')*)'|\$env:CLAUDE_PROJECT_DIR").unwrap();
        args = re
            .captures_iter(&expr)
            .map(|m| match m.get(1) {
                Some(word) => word.as_str().replace("''", "'"),
                None => PROJECT_DIR.to_string(),
            })
            .collect();
    }
    Some(args)
}
fn installed_cleanup(entry: &Value) -> bool {
    let Some(full) = hook_argv(entry) else {
        return false;
    };
    let args = unrooted(full.clone());
    let native = args.len() == 3 && (args[1] == "hook" || args[1] == "hooks") && args[2] == "coord";
    let python = args.len() == 4
        && args[1] == "-B"
        && args[3] == "hook"
        && args[2].replace('\\', "/").ends_with("/tools/coord.py")
        && regex::Regex::new(r"(?i)^python(?:[0-9]+(?:\.[0-9]+)*)?(?:\.exe)?$")
            .unwrap()
            .is_match(args[0].replace('\\', "/").rsplit('/').next().unwrap_or(""));
    (native || python)
        && *entry == json!({"hooks":[{"type":"command","command":hook_command(&full),"timeout":5}]})
}
fn coord_hooks(p: &Path, exe: &Path, claude: bool) -> Result<()> {
    let raw = text(p);
    let mut doc: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&raw)?
    };
    let obj = doc
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain an object"))?;
    let hm = obj
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain an object"))?;
    let command = hook_command(&if claude {
        rooted(exe, &["hook", "coord"])
    } else {
        vec![
            exe.to_string_lossy().into_owned(),
            "hook".into(),
            "coord".into(),
        ]
    });
    let entry = json!({"hooks":[{"type":"command","command":command,"timeout":5}]});
    let mut changed = false;
    for event in ["SubagentStop", "SessionEnd"] {
        let arr = hm
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| anyhow!("project hook entries must contain hooks arrays"))?;
        if arr.iter().any(|x| !x.is_object() || !x["hooks"].is_array()) {
            bail!("project hook entries must contain hooks arrays");
        }
        let old = arr.clone();
        arr.retain(|x| !installed_cleanup(x));
        arr.push(entry.clone());
        changed |= *arr != old;
    }
    if changed {
        put_json(p, &doc)?;
    }
    Ok(())
}
const SESSION_START_TIMEOUT: u64 = 60;
fn installed_session_start(entry: &Value) -> bool {
    hook_argv(entry).is_some_and(|full| {
        let args = unrooted(full.clone());
        args.len() == 3
            && args[1] == "hook"
            && args[2] == "session-start"
            && *entry
                == json!({"hooks":[{"type":"command","command":hook_command(&full),"timeout":SESSION_START_TIMEOUT}]})
    })
}
/// Install the Claude Code SessionStart hook, replacing an earlier harness copy and keeping
/// every other entry.
fn session_start_hook(p: &Path, exe: &Path) -> Result<()> {
    let raw = text(p);
    let mut doc: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&raw)?
    };
    let hm = doc
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain an object"))?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain an object"))?;
    let command = hook_command(&rooted(exe, &["hook", "session-start"]));
    let entry =
        json!({"hooks":[{"type":"command","command":command,"timeout":SESSION_START_TIMEOUT}]});
    let arr = hm
        .entry("SessionStart")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| anyhow!("project hook entries must contain hooks arrays"))?;
    if arr.iter().any(|x| !x.is_object() || !x["hooks"].is_array()) {
        bail!("project hook entries must contain hooks arrays");
    }
    let old = arr.clone();
    arr.retain(|x| !installed_session_start(x));
    arr.push(entry);
    if *arr != old {
        put_json(p, &doc)?;
    }
    Ok(())
}
const STUDIO_EDIT_MATCHER: &str = "^mcp__Roblox_Studio__multi_edit$";
const STUDIO_EDIT_TIMEOUT: u64 = 120;
fn installed_studio_edit(entry: &Value) -> bool {
    entry["matcher"] == STUDIO_EDIT_MATCHER
        && hook_argv(entry).is_some_and(|args| {
            let args = unrooted(args);
            args.len() == 4 && args[1..] == ["check", "studio", "--changed"]
        })
}
/// Install the Claude Code PostToolUse hook that checks each Studio `multi_edit` (guard 5),
/// replacing an earlier harness copy and keeping every other entry.
fn studio_edit_hook(p: &Path, exe: &Path) -> Result<()> {
    let raw = text(p);
    let mut doc: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&raw)?
    };
    let hm = doc
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain an object"))?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain an object"))?;
    let command = hook_command(&rooted(exe, &["check", "studio", "--changed"]));
    let entry = json!({"matcher": STUDIO_EDIT_MATCHER,
        "hooks":[{"type":"command","command":command,"timeout":STUDIO_EDIT_TIMEOUT}]});
    let arr = hm
        .entry("PostToolUse")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| anyhow!("project hook entries must contain hooks arrays"))?;
    if arr.iter().any(|x| !x.is_object() || !x["hooks"].is_array()) {
        bail!("project hook entries must contain hooks arrays");
    }
    let old = arr.clone();
    arr.retain(|x| !installed_studio_edit(x));
    arr.push(entry);
    if *arr != old {
        put_json(p, &doc)?;
    }
    Ok(())
}
/// Replaces the harness copy of one hook entry under `event`, keeping every other entry.
fn guard_hook(
    p: &Path,
    event: &str,
    entry: Value,
    ours: impl Fn(&Value) -> bool,
) -> Result<()> {
    let raw = text(p);
    let mut doc: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(&raw)?
    };
    let arr = doc
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain an object"))?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| anyhow!("project hooks must contain an object"))?
        .entry(event)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| anyhow!("project hook entries must contain hooks arrays"))?;
    if arr.iter().any(|x| !x.is_object() || !x["hooks"].is_array()) {
        bail!("project hook entries must contain hooks arrays");
    }
    let old = arr.clone();
    arr.retain(|x| !ours(x));
    arr.push(entry);
    if *arr != old {
        put_json(p, &doc)?;
    }
    Ok(())
}
/// Hook argv `[exe, (--root dir,) hook, <name>]` without the exe and root.
fn hook_words(entry: &Value) -> Vec<String> {
    hook_argv(entry)
        .map(|args| unrooted(args).into_iter().skip(1).collect())
        .unwrap_or_default()
}
const SPILL_READ_MATCHER: &str = "^mcp__Roblox_Studio__(script_read|multi_edit)$";
const SPILL_MATCHER: &str = "^mcp__Roblox_Studio__(script_read|execute_luau|script_grep)$";
/// Install the Claude Code spill guard: a PreToolUse hook that fixes a misnamed range, refuses
/// reads too large to return and routes dotted names to the harness tools, and a PostToolUse
/// hook that deletes spill files holding Studio text.
fn spill_hooks(p: &Path, exe: &Path) -> Result<()> {
    let command = hook_command(&rooted(exe, &["hook", "spill-guard"]));
    let ours = |x: &Value| hook_words(x) == ["hook", "spill-guard"];
    for (event, matcher) in [("PreToolUse", SPILL_READ_MATCHER), ("PostToolUse", SPILL_MATCHER)] {
        let entry = json!({"matcher": matcher,
            "hooks":[{"type":"command","command":command,"timeout":30}]});
        guard_hook(p, event, entry, ours)?;
    }
    Ok(())
}
/// Install the Claude Code PreToolUse hook that gives one agent at a time the Studio drive lease.
fn drive_hook(p: &Path, exe: &Path) -> Result<()> {
    let command = hook_command(&rooted(exe, &["hook", "drive"]));
    let matcher = format!(
        "^mcp__Roblox_Studio__({})$",
        crate::coord::DRIVING_TOOLS.join("|")
    );
    let entry = json!({"matcher": matcher,
        "hooks":[{"type":"command","command":command,"timeout":10}]});
    guard_hook(p, "PreToolUse", entry, |x| hook_words(x) == ["hook", "drive"])
}
/// Writes the Codex hook file: drops retired entries and installs the lease cleanup.
fn codex_hooks(p: &Path, exe: &Path) -> Result<()> {
    if p.exists() {
        let mut doc: Value = serde_json::from_str(&text(p))?;
        if migrate_hooks(&mut doc, false)? {
            if doc == json!({"hooks":{}}) {
                fs::remove_file(p)?
            } else {
                put_json(p, &doc)?
            }
        }
    }
    coord_hooks(p, exe, false)
}
/// Installs every Claude Code hook in a settings file whose retired entries are gone.
fn claude_hooks(p: &Path, exe: &Path) -> Result<()> {
    coord_hooks(p, exe, true)?;
    session_start_hook(p, exe)?;
    studio_edit_hook(p, exe)?;
    spill_hooks(p, exe)?;
    drive_hook(p, exe)
}
/// The hook files and events whose entries differ from what setup writes today, such as
/// `.claude/settings.json SessionEnd`. It runs setup's writers on a temporary copy of the hook
/// entries alone and leaves the project unchanged. Entry order does not count.
pub(crate) fn stale_hooks(project: &Path) -> Result<Vec<String>> {
    let project = project.canonicalize()?;
    let (_, exe) = executable_paths(&project)?;
    let scratch = tempfile::tempdir()?;
    let mut stale = Vec::new();
    for (name, claude) in [(".claude/settings.json", true), (".codex/hooks.json", false)] {
        let raw = text(&project.join(name));
        let doc: Value = if raw.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&raw).with_context(|| format!("{name} is malformed"))?
        };
        let installed = json!({"hooks": doc.get("hooks").cloned().unwrap_or_else(|| json!({}))});
        let copy = scratch.path().join("hooks.json");
        let mut written = installed.clone();
        if claude {
            migrate_hooks(&mut written, true)?;
        }
        put_json(&copy, &written)?;
        if claude {
            claude_hooks(&copy, &exe)?;
        } else {
            codex_hooks(&copy, &exe)?;
        }
        let written: Value = serde_json::from_str(&text(&copy))?;
        let entries = |doc: &Value, event: &str| {
            let mut rows: Vec<String> = doc["hooks"][event]
                .as_array()
                .into_iter()
                .flatten()
                .map(|entry| sorted(entry).to_string())
                .collect();
            rows.sort();
            rows
        };
        let events: BTreeSet<&String> = [&installed, &written]
            .into_iter()
            .filter_map(|doc| doc["hooks"].as_object())
            .flat_map(|hooks| hooks.keys())
            .collect();
        for event in events {
            if entries(&installed, event) != entries(&written, event) {
                stale.push(format!("{name} {event}"));
            }
        }
    }
    Ok(stale)
}
fn support(project: &Path, checkout: bool) -> Result<()> {
    let h = harness();
    let project = project.canonicalize()?;
    let exe = project_executable(&project)?;
    let command = exe.to_str().context("MCP executable path must be UTF-8")?;
    let args = [
        "--root",
        project.to_str().context("MCP project root must be UTF-8")?,
        "mcp",
    ];
    let codex = project.join(".codex/config.toml");
    let claude = project.join(".mcp.json");
    let codex_config = merge_codex(
        &read_config(&project, &codex)?,
        &fs::read_to_string(h.join("openai/config/project.toml"))?,
        command,
        &args,
    )?;
    let claude_config = merge_claude_mcp(&read_config(&project, &claude)?, command, &args)?;
    put(&codex, &codex_config)?;
    put(&claude, &claude_config)?;
    for host in ["codex", "claude"] {
        let root = project.join(if host == "codex" { ".codex" } else { ".claude" });
        for name in AGENTS {
            let ext = if host == "codex" { "toml" } else { "md" };
            let source = h
                .join(if host == "codex" {
                    "openai/agents"
                } else {
                    "anthropic/agents"
                })
                .join(format!("{}.{}", name, ext));
            copy(
                &source,
                &root.join("agents").join(format!("{}.{}", name, ext)),
            )?;
        }
        if host == "codex" {
            codex_hooks(&root.join("hooks.json"), &exe)?;
        } else {
            let p = root.join("settings.json");
            let raw = text(&p);
            let mut d: Value = if raw.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&raw).context("project Claude settings are malformed")?
            };
            let migrated = if migrate_hooks(&mut d, true)? {
                json_text(&d)?
            } else {
                raw
            };
            let merged = merge_claude(
                &migrated,
                &fs::read_to_string(h.join("anthropic/config/settings.json"))?,
            )?;
            put(&p, &merged)?;
            claude_hooks(&p, &exe)?;
        }
        let skills = if host == "codex" {
            project.join(".agents/skills")
        } else {
            root.join("skills")
        };
        fs::create_dir_all(&skills)?;
        if !checkout {
            remove(&skills.join("rblx-new-game"))?
        }
        for name in SKILLS
            .iter()
            .copied()
            .chain(checkout.then_some("rblx-new-game"))
        {
            link(&h.join("shared/skills").join(name), &skills.join(name))?;
        }
    }
    let rules = project.join(".claude/rules");
    remove(&rules.join("rblx-harness-delegation.md"))?;
    if rules.is_dir() && fs::read_dir(&rules)?.next().is_none() {
        fs::remove_dir(rules)?
    }
    Ok(())
}
fn render(project: &Path, manifest: &Value, places: &[String], assets: &[String]) -> Result<()> {
    let h = harness();
    let skill = h.join("shared/skills/rblx-new-game");
    let path = project.join("AGENTS.md");
    let existing = text(&path);
    let pattern = regex::Regex::new(&format!(
        "(?s){}.*?{}",
        regex::escape(GB),
        regex::escape(GE)
    ))?;
    let previous = pattern
        .find(&existing)
        .map_or(existing.as_str(), |m| m.as_str());
    let ptn = regex::Regex::new(r"(?ms)^## places\s*\n(.*?)(?:^## |<!-- END|\z)")?;
    let mut mapping = BTreeMap::new();
    if let Some(m) = ptn.captures(previous) {
        for line in m[1].lines() {
            if let Some((n, id)) = line.trim().split_once('|') {
                if !id.is_empty()
                    && id.bytes().all(|b| b.is_ascii_digit())
                    && id.bytes().any(|b| b != b'0')
                {
                    mapping.insert(n.to_string(), id.to_string());
                }
            }
        }
    }
    let places = places
        .iter()
        .map(|p| {
            mapping
                .get(p)
                .map_or_else(|| format!("- {}", p), |id| format!("{}|{}", p, id))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let field = |name: &str, default: &str| {
        manifest[name]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(default)
            .to_string()
    };
    let gameplay = field("gameplay", "Not recorded.");
    let mut summary = format!(
        "Gameplay loop: {}\n\nServices: {}\n\nControllers: {}",
        gameplay,
        field("services", "none"),
        field("controllers", "none")
    );
    let lacks = manifest["out_of_scope"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
        .collect::<Vec<_>>();
    if !lacks.is_empty() {
        summary.push_str(&format!("\n\nOut of scope: {}", lacks.join(", ")));
    }
    let template = fs::read_to_string(skill.join("AGENTS.md"))?
        .replace(
            "{{RULES}}",
            fs::read_to_string(h.join("shared/CORE.md"))?.trim(),
        )
        .replace("{{SUMMARY}}", &summary)
        .replace("{{PLACES}}", &places)
        .replace("{{ASSETS}}", if assets.is_empty() { "none" } else { "" });
    let rendered = if assets.is_empty() {
        template
    } else {
        fs::read_to_string(skill.join("AGENTS.md"))?
            .replace(
                "{{RULES}}",
                fs::read_to_string(h.join("shared/CORE.md"))?.trim(),
            )
            .replace("{{SUMMARY}}", &summary)
            .replace("{{PLACES}}", &places)
            .replace("{{ASSETS}}", &assets.join(", "))
    };
    let output = if existing.contains(GB) || existing.contains(GE) {
        if existing.matches(GB).count() != 1
            || existing.matches(GE).count() != 1
            || !pattern.is_match(&existing)
        {
            bail!("AGENTS.md has malformed harness guidance markers")
        }
        pattern
            .replace(&existing, |_: &regex::Captures| rendered.trim().to_string())
            .to_string()
    } else {
        format!(
            "{}{}{}\n",
            rendered.trim(),
            if existing.trim().is_empty() {
                ""
            } else {
                "\n\n"
            },
            existing.trim()
        )
    };
    put(&path, &output)?;
    let readme = project.join("README.md");
    if !readme.exists() {
        put(
            &readme,
            &fs::read_to_string(skill.join("README.md"))?
                .replace(
                    "{{PROJECT}}",
                    &project.file_name().unwrap_or_default().to_string_lossy(),
                )
                .replace("{{GAMEPLAY}}", &gameplay),
        )?
    }
    let path = project.join("CLAUDE.md");
    let existing = text(&path);
    let import = "@AGENTS.md";
    let out = if existing.contains(CB) || existing.contains(CE) {
        if existing.matches(CB).count() != 1
            || existing.matches(CE).count() != 1
            || existing.find(CB) > existing.find(CE)
        {
            bail!("CLAUDE.md has malformed harness import markers")
        }
        let a = existing.find(CB).unwrap();
        let b = existing.find(CE).unwrap() + CE.len();
        let (before, after) = (&existing[..a], &existing[b..]);
        if before.trim().is_empty() && after.trim().is_empty() {
            format!("{import}\n")
        } else {
            format!("{before}{import}{after}")
        }
    } else if existing.trim().is_empty() {
        format!("{import}\n")
    } else if existing.lines().any(|line| line.trim() == import) {
        existing
    } else {
        format!("{import}\n\n{existing}")
    };
    put(&path, &out)?;

    let tools = project.join("TOOLS.md");
    if fs::symlink_metadata(&tools).is_ok() {
        return Ok(());
    }
    let mut starter = tempfile::NamedTempFile::new_in(project)?;
    starter.write_all(include_bytes!("../shared/skills/rblx-new-game/TOOLS.md"))?;
    match starter.persist_noclobber(&tools) {
        Ok(_) => Ok(()),
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => Ok(()),
        Err(error) => {
            Err(error.error).with_context(|| format!("cannot create {}", tools.display()))
        }
    }
}
fn ensure_toolchain(root: &Path) -> Result<()> {
    if std::env::var("RBLX_HARNESS_TESTING").as_deref() != Ok("1") {
        crate::toolchain::install(root)?;
        // A globally installed harness can set up a different project's submodule.
        // Its MCP server uses the tools and Luau assets from its own source checkout.
        let runtime_root = crate::gates::harness_root();
        if fs::canonicalize(root)?
            != fs::canonicalize(&runtime_root).context(
                "the installed harness source checkout is missing; reinstall from this checkout",
            )?
        {
            crate::toolchain::install(&runtime_root)?;
        }
    }
    Ok(())
}
fn install(project: &Path, manifest: &mut Value) -> Result<()> {
    let project = fs::canonicalize(project).context("project directory is absent")?;
    if !project.join("rblx-harness").exists() {
        bail!("project has no rblx-harness submodule")
    }
    let places: Vec<String> = manifest["places"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| anyhow!("manifest has no places"))?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("invalid place name"))
        })
        .collect::<Result<_>>()?;
    ensure_toolchain(&harness())?;
    install_studio(&project, manifest, &places)
}

/// The project holds only manifest.json, the AGENTS.md block, CLAUDE.md, README.md, TOOLS.md and
/// `.gitignore`, plus the ignored agent-host support. No script trees or package links;
/// `harness studio organize` builds each place in Studio.
fn install_studio(project: &Path, manifest: &mut Value, places: &[String]) -> Result<()> {
    let mut assets = Vec::new();
    for v in manifest["assets"].as_array().cloned().unwrap_or_default() {
        let s = v
            .as_str()
            .ok_or_else(|| anyhow!("manifest assets must be a list of names"))?;
        // Older manifests may still list the retired plugins asset; it selects nothing.
        if s == "plugins" || s == "plugin" {
            continue;
        }
        if !ORDER.contains(&s) {
            bail!("unknown harness asset: {}", s)
        }
        if !assets.iter().any(|a| a == s) {
            assets.push(s.to_string());
        }
    }
    assets.sort_by_key(|a| ORDER.iter().position(|o| o == a));
    manifest["assets"] = json!(assets);
    managed(
        &project.join(".gitignore"),
        "# BEGIN rblx-new-game",
        "# END rblx-new-game",
        &[
            "/.agents/",
            "/.claude/",
            "/.codex/",
            "/.serena/",
            "/.roblox",
            ".DS_Store",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>(),
    )?;
    let marker = project.join(".roblox");
    if let Ok(m) = fs::symlink_metadata(&marker) {
        if m.file_type().is_symlink() || !m.is_file() {
            bail!(".roblox must be a regular file")
        }
    } else {
        put(&marker, "")?
    }
    support(project, false)?;
    let exe = project_executable(&project.canonicalize()?)?;
    match crate::guards::install_precommit_with(project, &exe)? {
        crate::guards::Precommit::Installed { chained, .. } => println!(
            "precommit|INSTALLED|file guard{}",
            if chained {
                "|chained=pre-commit.local"
            } else {
                ""
            }
        ),
        crate::guards::Precommit::Current { .. } => println!("precommit|CURRENT|file guard"),
        crate::guards::Precommit::NoRepository => {
            println!("precommit|SKIPPED|the project is not a git repository root; rerun setup after git init")
        }
    }
    render(project, manifest, places, &assets)?;
    match crate::docs::write_tools(project) {
        Ok(written) => println!(
            "docs|{}|TOOLS.md",
            if written { "WRITTEN" } else { "CURRENT" }
        ),
        Err(error) => println!("docs|WAITING|TOOLS.md|{error:#}; run `harness docs tools` after fixing it"),
    }
    println!(
        "setup-project|READY|places={}|assets={}",
        places.join(","),
        if assets.is_empty() {
            "none".into()
        } else {
            assets.join(",")
        }
    );
    let mapped = crate::studio::read_places_block(&project.join("AGENTS.md")).unwrap_or_default();
    for p in places {
        if mapped.contains_key(p) {
            println!("setup-project|NEXT|open {p} in Studio and run: harness studio organize --place {p}");
        } else {
            println!("setup-project|NEXT|open {p} in Studio and run: harness studio map {p}; then: harness studio organize --place {p}");
        }
    }
    Ok(())
}

fn add_missing(cur: &mut Value, defaults: &Value, label: &str) -> Result<bool> {
    let m = cur
        .as_object_mut()
        .ok_or_else(|| anyhow!("{} must contain an object", label))?;
    let mut changed = false;
    for (k, v) in defaults.as_object().unwrap() {
        let name = format!("{}.{}", label, k);
        if !m.contains_key(k) {
            m.insert(k.clone(), v.clone());
            changed = true
        } else if v.is_object() {
            changed |= add_missing(m.get_mut(k).unwrap(), v, &name)?
        } else if let Some(values) = v.as_array() {
            let a = m
                .get_mut(k)
                .unwrap()
                .as_array_mut()
                .ok_or_else(|| anyhow!("{} must contain an array", name))?;
            for x in values {
                if !a.contains(x) {
                    a.push(x.clone());
                    changed = true
                }
            }
        }
    }
    Ok(changed)
}
fn permissions(args: &[OsString]) -> Result<i32> {
    let mut install_profile = false;
    let mut relink = false;
    for arg in args {
        match arg.to_str().unwrap_or("") {
            "--install" => install_profile = true,
            "--relink" => relink = true,
            "--help" | "-h" => {
                println!("usage: permissions [--install | --relink]");
                return Ok(0);
            }
            _ => bail!("unrecognized argument: {}", arg.to_string_lossy()),
        }
    }
    if install_profile && relink {
        bail!("--install cannot be combined with --relink");
    }
    if relink {
        return run(&[
            OsString::from("--project"),
            std::env::current_dir()?.into_os_string(),
            OsString::from("--from-state"),
        ]);
    }
    let home = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".claude"));
    let home = if home.starts_with("~") {
        dirs::home_dir()
            .unwrap_or_default()
            .join(home.strip_prefix("~")?)
    } else {
        home
    };
    let p = home.join("rblx-harness-roblox.json");
    if install_profile {
        let exists = p.exists();
        let mut cur: Value = if exists {
            serde_json::from_str(&fs::read_to_string(&p)?)?
        } else {
            json!({})
        };
        let defs = json!({"sandbox":{"enabled":true,"filesystem":{"allowWrite":["~/.cache/harness"]},"network":{"allowedDomains":["raw.githubusercontent.com","github.com","codeload.github.com","objects.githubusercontent.com","release-assets.githubusercontent.com","localhost","127.0.0.1"]}}});
        let changed = add_missing(&mut cur, &defs, "profile")?;
        if changed {
            put(&p, &json_text(&cur)?)?;
        }
        println!(
            "permissions-profile|{}|optional; start Claude Code with --settings {}",
            if !changed {
                "PRESENT"
            } else if exists {
                "UPDATED"
            } else {
                "INSTALLED"
            },
            p.display()
        );
    } else {
        println!(
            "permissions-profile|{}|optional; default permissions supported",
            if p.is_file() { "PRESENT" } else { "ABSENT" }
        );
    }
    Ok(0)
}
pub fn run(args: &[OsString]) -> Result<i32> {
    if let Some(first) = args.first().and_then(|a| a.to_str()) {
        match first {
            "permissions" | "claude-permissions" | "anthropic-permissions" => {
                return permissions(&args[1..])
            }
            "codex-permissions" | "openai-permissions" => return codex_permissions(&args[1..]),
            _ => {}
        }
    }
    let mut project = None;
    let mut manifest = None;
    let mut from = false;
    let mut checkout = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.to_str().unwrap_or("") {
            "--project" => {
                project = Some(PathBuf::from(
                    it.next()
                        .ok_or_else(|| anyhow!("--project requires a value"))?,
                ))
            }
            "--manifest" => {
                manifest = Some(PathBuf::from(
                    it.next()
                        .ok_or_else(|| anyhow!("--manifest requires a value"))?,
                ))
            }
            "--from-state" => from = true,
            "--harness" => checkout = true,
            "--help" | "-h" => {
                println!("usage: setup (--project PROJECT | --harness) [--manifest MANIFEST] [--from-state]");
                return Ok(0);
            }
            _ => bail!("unrecognized argument: {}", a.to_string_lossy()),
        }
    }
    if checkout {
        if project.is_some() || manifest.is_some() || from {
            bail!("--harness cannot be combined with project manifest options");
        }
        let root = harness();
        ensure_toolchain(&root)?;
        support(&root, true)?;
        report_stale_binary(&root);
        println!(
            "setup-harness|READY|hosts=codex,claude|agents={}|skills={},rblx-new-game",
            AGENTS.join(","),
            SKILLS.join(",")
        );
        return Ok(0);
    }
    let project =
        fs::canonicalize(project.ok_or_else(|| anyhow!("--project or --harness is required"))?)?;
    if !from && manifest.is_none() {
        bail!("use --from-state or --manifest");
    }
    let default = project.join("manifest.json");
    let path = manifest.unwrap_or_else(|| default.clone());
    let mut doc: Value = serde_json::from_str(
        &fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?,
    )?;
    if !doc.is_object() {
        bail!("{} must contain an object", path.display());
    }
    install(&project, &mut doc)?;
    report_stale_binary(&harness());
    if fs::canonicalize(&path).ok() == fs::canonicalize(&default).ok() {
        put_json(&path, &doc)?;
    }
    crate::session_start::run_quiet(&project, false);
    Ok(0)
}

/// Install or inspect the optional Codex permission profile.
pub fn codex_permissions(args: &[OsString]) -> Result<i32> {
    const BEGIN: &str = "# BEGIN optional rblx-harness Roblox profile";
    const END: &str = "# END optional rblx-harness Roblox profile";
    const PROFILE: &str = r#"# BEGIN optional rblx-harness Roblox profile
[permissions.Roblox]
extends = ":workspace"

[permissions.Roblox.filesystem]
"~/.cache/harness" = "write"
"~/.cache/harness/creator-docs/.git" = "write"

[permissions.Roblox.filesystem.":workspace_roots"]
".agents" = "write"
".codex" = "write"
".git" = "write"
"rblx-harness/tools/bin" = "write"
"tools/bin" = "write"

[permissions.Roblox.network]
enabled = true

[permissions.Roblox.network.domains]
"raw.githubusercontent.com" = "allow"
"github.com" = "allow"
"codeload.github.com" = "allow"
"objects.githubusercontent.com" = "allow"
"release-assets.githubusercontent.com" = "allow"
"localhost" = "allow"
"127.0.0.1" = "allow"
# END optional rblx-harness Roblox profile"#;
    let mut install = false;
    let mut relink = false;
    for arg in args {
        match arg.to_str().unwrap_or("") {
            "--install" => install = true,
            "--relink" => relink = true,
            "--help" | "-h" => {
                println!("usage: permissions [--install | --relink]");
                return Ok(0);
            }
            _ => bail!("unrecognized argument: {}", arg.to_string_lossy()),
        }
    }
    if install && relink {
        bail!("--install cannot be combined with --relink");
    }
    if args.iter().any(|a| a == "--relink") {
        return run(&[
            OsString::from("--project"),
            std::env::current_dir()?.into_os_string(),
            OsString::from("--from-state"),
        ]);
    }
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex"));
    let home = if home.starts_with("~") {
        dirs::home_dir()
            .unwrap_or_default()
            .join(home.strip_prefix("~")?)
    } else {
        home
    };
    let path = home.join("config.toml");
    let current = text(&path);
    let present = regex::Regex::new(r"(?m)^\s*\[permissions\.Roblox\]\s*$")?;
    if !args.iter().any(|a| a == "--install") {
        println!(
            "permissions-profile|{}|optional; Full Access supported",
            if present.is_match(&current) {
                "PRESENT"
            } else {
                "ABSENT"
            }
        );
        return Ok(0);
    }
    let managed = regex::Regex::new(&format!(
        r"(?s){}.*?{}\s*",
        regex::escape(BEGIN),
        regex::escape(END)
    ))?;
    let unmanaged = managed.replace_all(&current, "").trim().to_string();
    if present.is_match(&unmanaged) {
        let header = regex::Regex::new(
            r#"(?m)^\s*\[permissions\.Roblox\.filesystem\.":workspace_roots"\]\s*$"#,
        )?;
        let mut updated = current.clone();
        let mut changed = false;
        if let Some(h) = header.find(&current) {
            let following = regex::Regex::new(r"(?m)^\s*\[")?;
            let end = following
                .find(&current[h.end()..])
                .map_or(current.len(), |m| h.end() + m.start());
            let section = &current[h.start()..end];
            let mut insertion = String::new();
            for name in [".agents", ".codex"] {
                let p = regex::Regex::new(&format!(r#"(?m)^\s*"{}"\s*="#, regex::escape(name)))?;
                if !p.is_match(section) {
                    insertion.push_str(&format!("\n\"{}\" = \"write\"", name));
                }
            }
            if !insertion.is_empty() {
                updated.insert_str(h.end(), &insertion);
                changed = true;
            }
        }
        if changed {
            put(&path, &updated)?;
            println!("permissions-profile|UPDATED|runtime directories allowed; Full Access remains supported");
        } else {
            println!("permissions-profile|PRESENT|optional; Full Access remains supported");
        }
    } else {
        put(
            &path,
            &format!(
                "{}{}{}\n",
                unmanaged,
                if unmanaged.is_empty() { "" } else { "\n\n" },
                PROFILE
            ),
        )?;
        println!(
            "permissions-profile|INSTALLED|optional; no profile selection or restart required"
        );
    }
    Ok(0)
}
