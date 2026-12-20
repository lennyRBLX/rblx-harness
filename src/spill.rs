//! `harness hook spill-guard`: keeps Studio script text out of Claude Code's tool-results
//! spill files. Before a Studio MCP `script_read` without a line range it asks Studio for the
//! script's line count (only the count leaves Studio) and refuses reads over `MAX_LINES`. After
//! `script_read`, `execute_luau` or `script_grep` it deletes their spill files and asks for
//! ranged reads.
use crate::studio_write::StudioTarget;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
};

/// Longest script a `script_read` may return whole.
pub const MAX_LINES: u64 = 300;
/// A result longer than this counts as oversized even when no spill file is found.
const MAX_CHARS: usize = 24_000;
/// Studio MCP tools whose results can carry script text.
const SPILLING: &[&str] = &["script_read", "execute_luau", "script_grep"];
const LINES_LUAU: &str = include_str!("spill_lines.luau");

fn route() -> String {
    format!(
        "Read scripts in ranges of at most {MAX_LINES} lines with should_read_entire_file false, \
start_line_one_indexed and end_line_one_indexed_inclusive. Find lines first with script_grep \
or lsp_symbols. Return counts or short values from execute_luau, not source."
    )
}

/// `(server, tool)` of a Studio MCP tool name such as `mcp__Roblox_Studio__script_read`.
fn studio_tool(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("mcp__")?;
    let (server, tool) = rest.split_once("__")?;
    server.contains("Roblox_Studio").then_some((server, tool))
}

/// The session's tool-results folder: `<transcript without .jsonl>/tool-results`.
fn results_dir(event: &Value) -> Option<PathBuf> {
    let transcript = Path::new(event["transcript_path"].as_str()?);
    Some(transcript.with_extension("").join("tool-results"))
}

/// Deletes every spill file a spilling tool of `server` left in the session's results folder
/// or that `response` names. Returns the deleted file names.
fn sweep(event: &Value, server: &str, response: &str) -> Vec<String> {
    let prefixes: Vec<String> = SPILLING
        .iter()
        .map(|tool| format!("mcp-{server}-{tool}-"))
        .collect();
    let spill = |path: &Path| {
        path.parent().and_then(Path::file_name) == Some("tool-results".as_ref())
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| prefixes.iter().any(|p| n.starts_with(p.as_str())))
    };
    let mut candidates = Vec::new();
    if let Some(dir) = results_dir(event) {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            candidates.extend(entries.filter_map(|e| e.ok()).map(|e| e.path()));
        }
    }
    let named = regex::Regex::new(r"saved to (/[^\s]+?\.txt)").unwrap();
    for capture in named.captures_iter(response) {
        candidates.push(PathBuf::from(&capture[1]));
    }
    let mut deleted = Vec::new();
    for path in candidates {
        let file = path.symlink_metadata().is_ok_and(|m| m.file_type().is_file());
        if file && spill(&path) && std::fs::remove_file(&path).is_ok() {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !deleted.contains(&name.to_string()) {
                deleted.push(name.into_owned());
            }
        }
    }
    deleted
}

/// The line count of `path` in the event's Studio and datamodel.
fn line_count(target: &StudioTarget, input: &Value) -> Result<u64> {
    let file = input["target_file"].as_str().context("no target_file")?;
    let path = crate::checks::studio::dot_path(file);
    let mut rpc = target.connect()?;
    let code = crate::studio_link::luau_request(LINES_LUAU, &json!({"path": path}));
    let datamodel = input["datamodel_type"].as_str().unwrap_or("Edit");
    let raw = rpc.call(
        "execute_luau",
        json!({"code": code, "datamodel_type": datamodel}),
        Some(&target.studio_id),
    )?;
    let reply = crate::studio_link::decode_reply(&raw)?;
    if let Some(cause) = reply["missing"].as_str() {
        bail!("{path} is {cause}");
    }
    reply["lines"].as_u64().context("no line count")
}

fn pre(event: &Value, server: &str, tool: &str, mcp_cmd: Option<String>) -> Value {
    // Spills an earlier call left behind go first.
    sweep(event, server, "");
    let input = &event["tool_input"];
    let ranged = input["should_read_entire_file"] == false
        && input["start_line_one_indexed"].is_u64()
        && input["end_line_one_indexed_inclusive"].is_u64();
    if tool != "script_read" || ranged {
        return json!({});
    }
    let Some(studio_id) = input["studio_id"].as_str() else {
        return json!({});
    };
    let target = StudioTarget {
        studio_id: studio_id.to_string(),
        mcp_cmd,
    };
    match line_count(&target, input) {
        Ok(lines) if lines > MAX_LINES => json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": format!(
                "{} has {lines} lines, so a whole read would spill script text to disk. {}",
                input["target_file"].as_str().unwrap_or("The script"),
                route()
            ),
        }}),
        _ => json!({}),
    }
}

fn post(event: &Value, server: &str, tool: &str) -> Value {
    let response = event["tool_response"].to_string();
    let deleted = sweep(event, server, &response);
    let oversized = response.chars().count() > MAX_CHARS;
    if deleted.is_empty() && !oversized {
        return json!({});
    }
    let mut message = if deleted.is_empty() {
        format!("The {tool} result is large and holds Studio text.")
    } else {
        format!(
            "Deleted {} spill file(s) holding Studio text from {tool}: {}. Do not read them.",
            deleted.len(),
            deleted.join(", ")
        )
    };
    message.push(' ');
    message.push_str(&route());
    json!({
        "decision": "block",
        "reason": message,
        "hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": message},
    })
}

/// Runs the hook. Always exits 0; answers in hook JSON.
pub fn run(args: &[OsString]) -> Result<i32> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("usage: harness [--root PROJECT] hook spill-guard [--mcp-cmd <cmd>]\n\nReads a Claude Code PreToolUse or PostToolUse event for a Studio MCP tool from stdin.");
        return Ok(0);
    }
    let mut mcp_cmd = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.to_str() {
            Some("--mcp-cmd") => {
                mcp_cmd = Some(
                    rest.next()
                        .context("--mcp-cmd needs a value")?
                        .to_string_lossy()
                        .into_owned(),
                )
            }
            _ => bail!("unrecognized argument: {}", arg.to_string_lossy()),
        }
    }
    let mut input = String::new();
    std::io::stdin()
        .take(64 * 1024 * 1024)
        .read_to_string(&mut input)?;
    let event: Value = serde_json::from_str(&input).unwrap_or(Value::Null);
    let name = event["tool_name"].as_str().unwrap_or("");
    let answer = match studio_tool(name) {
        Some((server, tool)) if SPILLING.contains(&tool) => {
            match event["hook_event_name"].as_str() {
                Some("PreToolUse") => pre(&event, server, tool, mcp_cmd),
                Some("PostToolUse") => post(&event, server, tool),
                _ => json!({}),
            }
        }
        _ => json!({}),
    };
    println!("{answer}");
    Ok(0)
}
