//! `studio artifact --path` and `studio output --out`: attribute values and console text of one
//! or more Studio windows, saved to files in a dot folder of the project. Values come in base64
//! pages and are checked against the length and digest Studio took of them.
use super::{
    ask, connect, environment, instance_path, logs, parse, print, refuse, targets, Side, Target,
    WindowNames,
};
use crate::source_digest::digest;
use crate::studio_link::{decode_reply, is_transport_error, luau_request, StudioRpc, TRUNCATED};
use crate::studio_write::escape_segment;
use anyhow::{anyhow, ensure, Context, Result};
use base64::Engine;
use clap::Parser;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
};

const COLLECT_LUAU: &str = include_str!("../studio_link/collect.luau");
/// Characters of values in one page; the connector cuts a return past 100,000.
const PAGE: usize = 90_000;
/// Files a reply names; `index.json` in each window's folder names all of them.
const NAMED_FILES: usize = 40;
/// Characters Studio's console keeps. It drops the first ones past that, with or without a marker.
pub(crate) const CONSOLE_LIMIT: usize = 20_000;
/// The Edit window also runs the server of a test without clients. Nothing in its console marks
/// where a run starts.
const EARLIER_LINES: &str = "the Edit window's console may start with lines of earlier runs";

#[derive(Parser)]
#[command(
    name = "studio artifact",
    about = "Save attribute values of an instance from one or more windows",
    after_help = "With --driver and --run instead of --path it collects one TestSupport artifact."
)]
struct AttributesArgs {
    #[command(flatten)]
    names: WindowNames,
    /// Datamodel of an Edit window's test: `Server` (default) or `Client` for every client.
    /// `Edit` reads the Edit window itself.
    #[arg(long, ignore_case = true)]
    side: Option<Side>,
    /// Escaped `/`-joined instance path or JSON array of names.
    #[arg(long)]
    path: String,
    /// Attribute of that instance to save; repeat it for several.
    #[arg(long, required_unless_present = "all", conflicts_with = "all")]
    attribute: Vec<String>,
    /// Save every attribute of the instance and its descendants.
    #[arg(long)]
    all: bool,
    /// Project-relative folder in a dot folder, such as .cache/P09. Each window gets its own
    /// folder there.
    #[arg(long)]
    out: String,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

#[derive(Parser)]
#[command(
    name = "studio output",
    about = "Save the console text of one or more windows",
    after_help = "With --script, --side and --run instead of --out it decodes one test run's buffer."
)]
struct ConsolesArgs {
    #[command(flatten)]
    names: WindowNames,
    /// With an Edit window: `Server`, `Client` for every client, or `Edit` for that window.
    /// Without it an Edit window stands for every window of its test.
    #[arg(long, ignore_case = true)]
    side: Option<Side>,
    /// Project-relative folder in a dot folder, such as .cache/P09. Each window's text goes to
    /// `console.log` in its own folder there. A console keeps only its last 20,000 characters.
    #[arg(long)]
    out: String,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

/// A project-relative folder that is a dot folder or lies in one.
fn dot_folder(name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    let parts: Vec<Component> = path.components().collect();
    ensure!(
        !parts.is_empty() && parts.iter().all(|c| matches!(c, Component::Normal(_))),
        "bad-path: --out takes a project-relative folder without '..'"
    );
    ensure!(
        parts.iter().any(|c| c.as_os_str().to_string_lossy().starts_with('.')),
        "bad-path: keep collected files in a dot folder such as .cache/"
    );
    Ok(path.to_path_buf())
}

/// An escaped instance name as a file or folder name. Names of dots alone would leave the folder.
fn file_name(escaped: &str) -> String {
    if escaped.chars().all(|c| c == '.') {
        escaped.replace('.', "%2E")
    } else {
        escaped.to_string()
    }
}

/// `name`, or `name~2` and so on when the file system would take it for one in `used`.
fn unused(used: &mut BTreeSet<String>, name: &str, extension: &str) -> String {
    let mut candidate = format!("{name}{extension}");
    let mut next = 2;
    while !used.insert(candidate.to_lowercase()) {
        candidate = format!("{name}~{next}{extension}");
        next += 1;
    }
    candidate
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let folder = path.parent().context("a collected file needs a folder")?;
    fs::create_dir_all(folder)?;
    let temp = tempfile::NamedTempFile::new_in(folder)?;
    fs::write(temp.path(), bytes)?;
    temp.persist(path)?;
    Ok(())
}

/// Asks each client for its player and gives every window a folder name: `server`, `edit` or
/// `client-<player>`. Tags stay out of file names.
fn folders(rpc: &mut StudioRpc, windows: &mut [Target]) -> Vec<String> {
    let mut used = BTreeSet::new();
    windows
        .iter_mut()
        .map(|window| {
            if window.side != Side::Client {
                return unused(&mut used, &window.side.name().to_lowercase(), "");
            }
            if window.player.is_none() {
                let reply = ask(rpc, window, json!({"op": "ping"})).unwrap_or(Value::Null);
                window.player = reply["player"].as_str().map(str::to_string);
            }
            let player = window.player.as_deref().map(|p| format!("client-{}", escape_segment(p)));
            unused(&mut used, player.as_deref().unwrap_or("client"), "")
        })
        .collect()
}

/// One attribute value as Studio's snapshot holds it.
struct Attribute {
    path: String,
    name: String,
    kind: String,
    bytes: usize,
    digest: String,
    text: Vec<u8>,
}

/// Runs one collect op. The ops can be repeated, so a lost connection is retried once.
fn collect(rpc: &mut StudioRpc, window: &Target, request: &Value) -> Result<Value> {
    let arguments = json!({"code": luau_request(COLLECT_LUAU, request), "datamodel_type": window.side.name()});
    let text = match rpc.call("execute_luau", arguments.clone(), Some(&window.studio_id)) {
        Err(error) if is_transport_error(&error) => {
            rpc.reconnect()?;
            rpc.call("execute_luau", arguments, Some(&window.studio_id))?
        }
        other => other?,
    };
    decode_reply(&text)
}

/// Every value of the snapshot `id`, each checked against its length and digest.
fn pages(rpc: &mut StudioRpc, window: &Target, id: &str, count: usize) -> Result<Vec<Attribute>> {
    let mut found: Vec<Attribute> = Vec::with_capacity(count);
    let mut cursor = (1u64, 0u64);
    while count > 0 {
        let page = collect(
            rpc,
            window,
            &json!({"op": "page", "id": id, "row": cursor.0, "offset": cursor.1, "budget": PAGE}),
        )?;
        for item in page["items"].as_array().into_iter().flatten() {
            let text = |key: &str| item[key].as_str().unwrap_or_default().to_string();
            if item["offset"] == 0 {
                found.push(Attribute {
                    path: text("path"),
                    name: text("name"),
                    kind: text("type"),
                    bytes: item["bytes"].as_u64().context("studio-collect: a value has no length")? as usize,
                    digest: text("digest"),
                    text: Vec::new(),
                });
            }
            let row = found.len() as u64;
            let last = found.last_mut().context("studio-collect: the first page starts inside a value")?;
            ensure!(
                item["row"] == row && item["offset"] == last.text.len() as u64,
                "studio-collect-gap: {} of {} continues at the wrong place",
                last.name,
                last.path
            );
            let data = item["data"].as_str().context("studio-collect: a chunk has no data")?;
            last.text.extend(base64::engine::general_purpose::STANDARD.decode(data)?);
        }
        match (page["next"][0].as_u64(), page["next"][1].as_u64()) {
            (Some(row), Some(offset)) if (row, offset) > cursor => cursor = (row, offset),
            (None, None) => break,
            _ => return Err(anyhow!("studio-collect-stalled: a page made no progress")),
        }
    }
    ensure!(found.len() == count, "studio-collect-incomplete: {} of {count} values", found.len());
    for value in &found {
        ensure!(
            value.text.len() == value.bytes && digest(&value.text) == value.digest,
            "studio-collect-corrupt: {} of {} does not match its length and digest",
            value.name,
            value.path
        );
    }
    Ok(found)
}

/// The values `names` (or every one, without names) of `path` in one window, and the names it
/// lacks. `Err` in the inner result says why the instance was not found.
type Snapshot = std::result::Result<(Vec<Attribute>, Vec<Value>), String>;

fn snapshot(rpc: &mut StudioRpc, window: &Target, path: &str, names: Option<&[String]>) -> Result<Snapshot> {
    let id = uuid::Uuid::new_v4().simple().to_string();
    let started = collect(rpc, window, &json!({"op": "start", "id": id, "path": path, "names": names}))?;
    if started["status"] != "started" {
        return Ok(Err(started["status"].as_str().unwrap_or("unknown").to_string()));
    }
    let count = started["count"].as_u64().context("studio-collect: no value count")? as usize;
    let found = pages(rpc, window, &id, count);
    let cleared = collect(rpc, window, &json!({"op": "clear", "id": id}));
    let found = found?;
    cleared?;
    Ok(Ok((found, started["absent"].as_array().cloned().unwrap_or_default())))
}

/// Writes text values to `<folder>/<instance path>/<attribute>.json` or `.txt` and lists every
/// value in `<folder>/index.json`. Returns the files of the text values.
fn save(folder: &Path, values: &[Attribute]) -> Result<Vec<String>> {
    let mut used = BTreeSet::new();
    let mut files = Vec::new();
    let mut index = Vec::new();
    for value in values {
        let mut row = json!({"path": value.path, "attribute": value.name, "type": value.kind,
                             "bytes": value.bytes, "digest": value.digest});
        if value.kind == "string" {
            let structured = matches!(value.text.first(), Some(b'{' | b'['))
                && serde_json::from_slice::<serde::de::IgnoredAny>(&value.text).is_ok();
            let instance = value.path.split('/').map(file_name).collect::<Vec<_>>().join("/");
            let name = format!("{instance}/{}", escape_segment(&value.name));
            let file = unused(&mut used, &name, if structured { ".json" } else { ".txt" });
            write(&folder.join(&file), &value.text)?;
            files.push(folder.join(&file).display().to_string());
            row["file"] = json!(file);
        } else {
            let text = String::from_utf8_lossy(&value.text);
            row["value"] = serde_json::from_str(&text).unwrap_or_else(|_| json!(text));
        }
        index.push(row);
    }
    write(&folder.join("index.json"), &serde_json::to_vec_pretty(&index)?)?;
    Ok(files)
}

fn collect_attributes(a: AttributesArgs) -> Result<i32> {
    let path = instance_path(&a.path)?;
    let out = match dot_folder(&a.out) {
        Ok(out) => out,
        Err(error) => return Ok(refuse("refused", json!({"cause": "bad-path", "detail": error.to_string()}))),
    };
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let (mut windows, _) = match targets(&mut rpc, &a.names, a.side, false)? {
        Ok(found) => found,
        Err(code) => return Ok(code),
    };
    let names = (!a.all).then_some(a.attribute.as_slice());
    let mut complete = true;
    let mut replies = Vec::new();
    let labels = folders(&mut rpc, &mut windows);
    for (window, label) in windows.iter().zip(labels) {
        let mut row = window.row();
        match snapshot(&mut rpc, window, &path, names) {
            Ok(Ok((values, absent))) => {
                let folder = out.join(label);
                let mut files = save(&folder, &values)?;
                row["folder"] = json!(folder.display().to_string());
                row["values"] = json!(values.len());
                row["bytes"] = json!(values.iter().map(|v| v.bytes).sum::<usize>());
                if files.len() > NAMED_FILES {
                    row["more_files"] = json!(files.len() - NAMED_FILES);
                    files.truncate(NAMED_FILES);
                }
                row["files"] = json!(files);
                if !absent.is_empty() || values.is_empty() {
                    complete = false;
                    row["absent"] = json!(absent);
                }
            }
            Ok(Err(cause)) => {
                complete = false;
                row["cause"] = json!(cause);
            }
            Err(error) => {
                complete = false;
                row["cause"] = json!(format!("{error:#}"));
            }
        }
        replies.push(row);
    }
    print(json!({"status": if complete { "collected" } else { "incomplete" }, "path": path, "windows": replies}));
    Ok(if complete { 0 } else { 2 })
}

/// How to get the lines a full console dropped.
fn lost_lines() -> String {
    let folder = logs::default_folder().map(|folder| format!(" in {}", folder.display()));
    format!(
        "the console keeps only its last {CONSOLE_LIMIT} characters, so earlier lines may be missing; Studio's own log file{} still holds them: read it with `harness studio output --input <log>`",
        folder.unwrap_or_default()
    )
}

fn collect_consoles(a: ConsolesArgs) -> Result<i32> {
    let out = match dot_folder(&a.out) {
        Ok(out) => out,
        Err(error) => return Ok(refuse("refused", json!({"cause": "bad-path", "detail": error.to_string()}))),
    };
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let (mut windows, tests) = match targets(&mut rpc, &a.names, a.side, true)? {
        Ok(found) => found,
        Err(code) => return Ok(code),
    };
    // A console belongs to the window, so a playing Edit window counts once.
    let mut seen = BTreeSet::new();
    windows.retain(|w| seen.insert(w.studio_id.clone()));
    let mut complete = true;
    let mut replies = Vec::new();
    let labels = folders(&mut rpc, &mut windows);
    for (window, label) in windows.iter().zip(labels) {
        let mut row = window.row();
        match rpc.call("get_console_output", json!({}), Some(&window.studio_id)) {
            Ok(text) => {
                let file = out.join(label).join("console.log");
                write(&file, text.as_bytes())?;
                row["file"] = json!(file.display().to_string());
                row["bytes"] = json!(text.len());
                row["lines"] = json!(text.lines().count());
                let mut notes = Vec::new();
                if window.side == Side::Edit || tests.iter().any(|t| t.edit == window.studio_id) {
                    notes.push(EARLIER_LINES.to_string());
                }
                if text.chars().count() >= CONSOLE_LIMIT || text.trim_end().ends_with(TRUNCATED) {
                    row["truncated"] = json!(true);
                    notes.push(lost_lines());
                }
                if !notes.is_empty() {
                    row["detail"] = json!(notes.join("; "));
                }
            }
            Err(error) => {
                complete = false;
                row["cause"] = json!(format!("{error:#}"));
            }
        }
        replies.push(row);
    }
    print(json!({"status": if complete { "saved" } else { "incomplete" }, "windows": replies}));
    Ok(if complete { 0 } else { 2 })
}

/// `studio artifact --path`: saves attribute values and returns the exit code.
pub fn run_attributes(args: &[OsString]) -> Result<i32> {
    environment(match parse::<AttributesArgs>("studio artifact", args) {
        Ok(a) => collect_attributes(a),
        Err(code) => Ok(code),
    })
}

/// `studio output --out`: saves console text and returns the exit code.
pub fn run_consoles(args: &[OsString]) -> Result<i32> {
    environment(match parse::<ConsolesArgs>("studio output", args) {
        Ok(a) => collect_consoles(a),
        Err(code) => Ok(code),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_the_folder_and_apart() {
        assert!(dot_folder(".cache/P09").is_ok());
        for bad in ["", "results/P09", ".cache/../src", "/tmp/.cache"] {
            assert!(dot_folder(bad).is_err(), "{bad}");
        }
        assert_eq!(file_name(".."), "%2E%2E");
        assert_eq!(file_name("a%2Fb"), "a%2Fb");
        let mut used = BTreeSet::new();
        assert_eq!(unused(&mut used, "Probe/Rows", ".txt"), "Probe/Rows.txt");
        assert_eq!(unused(&mut used, "Probe/rows", ".txt"), "Probe/rows~2.txt");
    }
}
