//! `harness hook spill-guard`: keeps Studio script text out of Claude Code's tool-results
//! spill files and routes calls Studio's script tools cannot serve. Before a Studio MCP
//! `script_read` it renames a misnamed range end, asks Studio how many characters the read
//! would return (only counts leave Studio) and refuses one over `MAX_CHARS`, whole or ranged.
//! Before `script_read` or `multi_edit` it refuses a dot path that only a script with a dotted
//! name fits and names the harness tool. After `script_read`, `execute_luau` or `script_grep`
//! it deletes their spill files and asks for smaller reads.
use crate::lsp::paths::{parse_spec, spec_names};
use crate::studio_link::StudioRpc;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
};

/// Longest result text, in characters, a Studio script tool may return. Claude Code saves
/// longer ones to disk.
const MAX_CHARS: usize = 24_000;
/// Studio MCP tools whose results can carry script text.
const SPILLING: &[&str] = &["script_read", "execute_luau", "script_grep"];
const LINES_LUAU: &str = include_str!("spill_lines.luau");
/// Seconds each Studio request may take before the call goes through unchecked: the handshake
/// and the probe together stay under the hook's 30 s limit in `setup`.
const STUDIO_SECONDS: u64 = 10;
/// The range end Studio's `script_read` takes, and the name agents often write.
const RANGE_END: &str = "end_line_one_indexed_inclusive";
const SHORT_RANGE_END: &str = "end_line_one_indexed";

fn route() -> String {
    format!(
        "A result holds at most {MAX_CHARS} characters. Page any script with read_script on the \
rblx_harness server, or read a range with should_read_entire_file false, start_line_one_indexed \
and {RANGE_END}. Find lines first with search_scripts, or outline a script with lsp_symbols. \
Return counts or short values from execute_luau, not source."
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

/// What Studio says about the script a call names: `lines` with the `chars` its lines `range`
/// (default: all) return and the last line that `fits`, or `missing` with its cause and, when
/// one script with a dotted name fits the path, `dotted` with that script's instance path.
fn probe(
    file: &str,
    input: &Value,
    range: Option<(u64, u64)>,
    mcp_cmd: Option<&str>,
) -> Result<Value> {
    let studio_id = input["studio_id"].as_str().context("no studio_id")?;
    let path = crate::checks::studio::dot_path(file);
    let dots = parse_spec(file).map_or(file.to_string(), |spec| spec_names(&spec).join("."));
    let mut request = json!({"path": path, "dots": dots, "limit": MAX_CHARS});
    if let Some((first, last)) = range {
        request["first"] = json!(first.max(1));
        request["last"] = json!(last);
    }
    let code = crate::studio_link::luau_request(LINES_LUAU, &request);
    let datamodel = input["datamodel_type"].as_str().unwrap_or("Edit");
    let raw = StudioRpc::new(mcp_cmd, STUDIO_SECONDS)?.call(
        "execute_luau",
        json!({"code": code, "datamodel_type": datamodel}),
        Some(studio_id),
    )?;
    crate::studio_link::decode_reply(&raw)
}

/// Moves a ranged read's misnamed end to the name Studio takes. Returns whether it did. A client
/// sends the value of a name outside the tool's schema as text, so digits become a number.
fn rename_range_end(input: &mut Value) -> bool {
    if input["should_read_entire_file"] != false || !input[RANGE_END].is_null() {
        return false;
    }
    let Some(fields) = input.as_object_mut() else {
        return false;
    };
    match fields.remove(SHORT_RANGE_END) {
        Some(end) => {
            let number = end.as_str().and_then(|text| text.trim().parse::<u64>().ok());
            fields.insert(RANGE_END.into(), number.map_or(end, |line| json!(line)));
            true
        }
        None => false,
    }
}

fn deny(reason: String) -> Value {
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }})
}

fn pre(event: &Value, server: &str, tool: &str, mcp_cmd: Option<&str>) -> Value {
    // Spills an earlier call left behind go first.
    sweep(event, server, "");
    let mut input = event["tool_input"].clone();
    let read = tool == "script_read";
    // `updatedInput` without a decision leaves the call to the user's permission rules.
    let pass = match read && rename_range_end(&mut input) {
        true => json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "updatedInput": input}}),
        false => json!({}),
    };
    let file = input[if read { "target_file" } else { "file_path" }].as_str().unwrap_or("");
    let line = |key: &str| input[key].as_u64();
    let range = line("start_line_one_indexed")
        .zip(line(RANGE_END))
        .filter(|_| read && input["should_read_entire_file"] == false);
    let Ok(found) = probe(file, &input, range, mcp_cmd) else {
        return pass;
    };
    if let Some(path) = found["dotted"].as_str() {
        let route = if read { "read_script" } else { "edit_script" };
        return deny(format!(
            "Studio's {tool} splits a path at every dot, so it cannot reach {path}. Call {route} on \
the rblx_harness server with path {path:?} and studio_id {}.",
            input["studio_id"]
        ));
    }
    match found["chars"].as_u64() {
        Some(chars) if read && chars > MAX_CHARS as u64 => {
            let first = range.map_or(1, |(first, _)| first.max(1));
            let what = match range {
                Some((_, last)) => format!("Lines {first} to {last} of {file} hold {chars}"),
                None => format!("{file} has {} lines, which hold {chars}", found["lines"]),
            };
            let fits = match found["fits"].as_u64() {
                Some(fits) if fits >= first => format!("Lines {first} to {fits} fit in one read."),
                _ => format!("Line {first} alone is longer."),
            };
            deny(format!(
                "{what} characters, so the read would spill script text to disk. {fits} {}",
                route()
            ))
        }
        _ => pass,
    }
}

/// Characters of text in a tool response: a string, content blocks, or an object that holds
/// them. Any other shape counts as its JSON.
fn text_chars(response: &Value) -> usize {
    match response {
        Value::String(text) => text.chars().count(),
        Value::Array(blocks) => blocks.iter().map(text_chars).sum(),
        Value::Object(fields) => match (fields.get("text"), fields.get("content")) {
            (Some(text), _) => text_chars(text),
            (_, Some(content)) => text_chars(content),
            _ => response.to_string().chars().count(),
        },
        _ => 0,
    }
}

fn post(event: &Value, server: &str, tool: &str) -> Value {
    let response = event["tool_response"].to_string();
    let deleted = sweep(event, server, &response);
    let oversized = text_chars(&event["tool_response"]) > MAX_CHARS;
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
        Some((server, tool)) => match event["hook_event_name"].as_str() {
            Some("PreToolUse") if matches!(tool, "script_read" | "multi_edit") => {
                pre(&event, server, tool, mcp_cmd.as_deref())
            }
            Some("PostToolUse") if SPILLING.contains(&tool) => post(&event, server, tool),
            _ => json!({}),
        },
        None => json!({}),
    };
    println!("{answer}");
    Ok(0)
}
