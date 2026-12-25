//! `search_scripts`, `read_script` and `edit_script`: find text across a place's scripts, and
//! read and edit one script by any instance path, dotted names included. The broker answers
//! searches and reads from the text the editor shows; edits run `harness studio source persist
//! --pairs`, which owns the digest, draft and `check studio` checks.
use super::{native_call, reply, Harness};
use crate::{
    lsp::{
        self,
        docs::Docs,
        page::{chars, PAGE_CHARS},
        paths,
    },
    studio_write::StudioTarget,
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use rmcp::{
    handler::server::{common::schema_for_output, wrapper::Parameters},
    model::CallToolResult,
    tool, tool_router,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// Longest wait for Studio to list a place again after a test opened or closed.
const SETTLE: Duration = Duration::from_secs(5);

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchScripts {
    /// Place name from the AGENTS.md places block; omit when the project has one place.
    #[schemars(length(min = 1, max = 128))]
    place: Option<String>,
    /// Studio id from list_roblox_studios, instead of place.
    #[schemars(length(min = 1, max = 128))]
    studio_id: Option<String>,
    /// Texts to find, each within one line. Plain text, not patterns; case counts.
    #[schemars(length(min = 1, max = 16), inner(length(min = 1, max = 200)))]
    queries: Vec<String>,
    /// Read the queries as Rust regular expressions, such as `Fire(Client|All)\(`; `(?i)`
    /// ignores case. Default false.
    regex: Option<bool>,
    /// Search only the scripts at or under this folder, service or script, by instance path.
    #[schemars(length(min = 1))]
    root: Option<String>,
    /// Lines to add before and after each hit, 0 to 20. Default 0.
    #[schemars(range(max = 20))]
    context: Option<usize>,
    /// Hits to return, 1 to 500. Default 100; a page of 12,000 characters may hold fewer.
    #[schemars(range(min = 1, max = 500))]
    limit: Option<usize>,
    /// The next_cursor of the page before, with the other arguments unchanged.
    cursor: Option<usize>,
    /// Search vendored code too: `_Index` folders and the harness's vendored packages. A root
    /// inside such a folder searches it without this. Default false.
    vendored: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[allow(dead_code)]
struct QueryCount {
    query: String,
    /// Lines that match it.
    lines: usize,
}

#[derive(Deserialize, JsonSchema)]
#[allow(dead_code)]
struct ScriptHit {
    /// Instance path, in the form read_script takes.
    path: String,
    /// 1-based line.
    line: usize,
    /// The line. One over 300 characters is cut around its first match, between `…`.
    text: String,
    /// True when `text` is cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clipped: Option<bool>,
    /// The queries the line matches, when the call has several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    queries: Option<Vec<String>>,
    /// With context: the lines before, each as `<number>→<text>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<String>,
    /// With context: the lines after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    after: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[allow(dead_code)]
struct ScriptHits {
    place: String,
    /// Scripts searched.
    searched: usize,
    /// Vendored scripts left out. Absent when none was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    vendored_skipped: Option<usize>,
    /// Each query with its matching lines on all pages.
    queries: Vec<QueryCount>,
    /// Hits on all pages.
    total: usize,
    /// Matching lines by path, then line.
    hits: Vec<ScriptHit>,
    /// The cursor of the next page. Absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next_cursor: Option<usize>,
    /// Scripts searched as open editor drafts, which differ from the stored source. Absent
    /// without any; at most 50, with `drafts_total` when there are more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    drafts: Option<Vec<String>>,
    /// Scripts left out because their text is not UTF-8. Absent without any; at most 50, with
    /// `not_utf8_total` when there are more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    not_utf8: Option<Vec<String>>,
    /// `play-mode-stale` when the place is playing and the last Edit snapshot answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stale: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadScript {
    /// Place name from the AGENTS.md places block; omit when the project has one place.
    #[schemars(length(min = 1, max = 128))]
    place: Option<String>,
    /// Studio id from list_roblox_studios, instead of place.
    #[schemars(length(min = 1, max = 128))]
    studio_id: Option<String>,
    /// Instance path joined with `/` from the service, such as
    /// ServerScriptService/Tests/LIVE.Combat, a JSON array of names written as a string, or a
    /// dot path when no name in it holds a dot.
    #[schemars(length(min = 1))]
    path: String,
    /// First line, 1-based. Default 1.
    #[schemars(range(min = 1))]
    start_line: Option<usize>,
    /// Last line, inclusive. Default: the script's end.
    #[schemars(range(min = 1))]
    end_line: Option<usize>,
    /// Return only the lines that contain this text. Plain text, not a pattern; case counts.
    #[schemars(length(min = 1))]
    find: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[allow(dead_code)]
struct ScriptPage {
    place: String,
    /// The open Studio that holds the place. Absent while it plays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    studio_id: Option<String>,
    /// Exact instance path, joined with `/`.
    path: String,
    class_name: String,
    /// Digest of the stored source, for edit_script's expected_digest.
    digest: String,
    /// True when the text is an open draft that differs from the stored source. edit_script
    /// refuses the script until the draft is committed or discarded in Studio.
    draft: bool,
    /// Lines in the script.
    lines: usize,
    /// The lines, each as `<number>→<text>`.
    text: String,
    /// The start_line of the next page. Absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next_line: Option<usize>,
    /// With find: matching lines from start_line to end_line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    matches: Option<usize>,
    /// Numbers of lines too long for a page, which `text` holds only the start of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clipped: Option<Vec<usize>>,
    /// `play-mode-stale` when the place is playing and the last Edit snapshot answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stale: Option<String>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Pair {
    /// Exact text that occurs once in the script.
    #[schemars(length(min = 1))]
    find: String,
    /// Text to put in its place; empty deletes it.
    replace: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EditScript {
    /// Place name from the AGENTS.md places block; omit when the project has one place.
    #[schemars(length(min = 1, max = 128))]
    place: Option<String>,
    /// Studio id from list_roblox_studios, instead of place.
    #[schemars(length(min = 1, max = 128))]
    studio_id: Option<String>,
    /// Instance path, in any form read_script takes.
    #[schemars(length(min = 1))]
    path: String,
    /// Find-and-replace pairs, applied in order to the stored source.
    #[schemars(length(min = 1, max = 64))]
    pairs: Vec<Pair>,
    /// The digest read_script returned; the edit is refused when the stored source has changed
    /// since. Default: the digest when this call starts.
    expected_digest: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[allow(dead_code)]
struct ScriptEdit {
    place: String,
    path: String,
    /// `committed`: the edit is in Studio, whatever the checks found.
    status: String,
    /// Digest of the new source.
    digest: String,
    /// The `check studio` result for the script: its status and one summary line per new
    /// finding.
    checks: Value,
}

/// The AGENTS.md place a call names: `place`, else the one `studio_id` holds, else None for a
/// project with one place.
fn place_name(
    root: &Path,
    place: Option<String>,
    studio_id: Option<String>,
) -> Result<Option<String>> {
    let Some(studio_id) = studio_id else {
        return Ok(place);
    };
    let target = StudioTarget {
        studio_id,
        mcp_cmd: None,
    };
    let mut rpc = target.connect()?;
    let deadline = Instant::now() + SETTLE;
    let place_id = loop {
        let studios = rpc.list_studios()?;
        let studio = studios.iter().find(|s| s["id"] == target.studio_id.as_str());
        let place_id = studio.and_then(|s| {
            s["place_id"].as_u64().or_else(|| s["place_id"].as_str()?.parse().ok())
        });
        // Studio lists no PlaceId for a moment while a test opens or closes.
        match (studio, place_id.unwrap_or(0)) {
            (None, _) => bail!(
                "unknown-studio: {} is not in the Studio list; take an id from list_roblox_studios",
                target.studio_id
            ),
            (Some(_), 0) if Instant::now() < deadline => std::thread::sleep(SETTLE / 10),
            (Some(_), place_id) => break place_id,
        }
    };
    let (name, _) = crate::studio::read_places_block(&root.join("AGENTS.md"))?
        .into_iter()
        .find(|(_, id)| *id == place_id)
        .ok_or_else(|| {
            anyhow!("unmapped-place: AGENTS.md places has no PlaceId {place_id}; map it with `harness studio map <Name>`")
        })?;
    ensure!(
        place.as_ref().is_none_or(|p| *p == name),
        "bad-request: studio_id {} holds {name}, not {}",
        target.studio_id,
        place.unwrap_or_default()
    );
    Ok(Some(name))
}

/// Answers a `read_script` query from `docs`, the place's last Edit sync. `live` is the id of the
/// open Edit Studio, or None while the place plays.
pub(crate) fn read(args: &Value, place: &str, docs: &Docs, live: Option<&str>) -> Result<Value> {
    let spec = paths::parse_spec(
        args["path"]
            .as_str()
            .context("bad-request: path is required")?,
    )?;
    let path = paths::resolve(&spec, docs.paths())?;
    let doc = docs.script(&path)?;
    let mut head = json!({"place": place, "path": path, "class_name": doc.class_name,
                          "digest": docs.stored_digest(&path, doc),
                          "draft": docs.drafts.contains_key(&path)});
    match live {
        Some(studio_id) => head["studio_id"] = json!(studio_id),
        None => head["stale"] = json!("play-mode-stale"),
    }
    page(head, &doc.text, args)
}

/// Characters `text` takes inside a JSON string.
fn json_chars(text: &str) -> usize {
    chars(&json!(text)) - 2
}

/// Adds the requested lines of `text` to `head` until the result's JSON would pass
/// `PAGE_CHARS`; `next_line` is then the first line left out.
fn page(mut head: Value, text: &str, args: &Value) -> Result<Value> {
    let lines: Vec<&str> = text.lines().collect();
    let start = args["start_line"].as_u64().unwrap_or(1) as usize;
    let end = args["end_line"]
        .as_u64()
        .map_or(lines.len(), |n| (n as usize).min(lines.len()));
    ensure!(
        start == 1 || start <= lines.len(),
        "bad-range: start_line {start} is past the last line ({})",
        lines.len()
    );
    ensure!(
        args["end_line"]
            .as_u64()
            .is_none_or(|n| n as usize >= start),
        "bad-range: end_line is before start_line {start}"
    );
    let find = args["find"].as_str();
    ensure!(
        !find.is_some_and(|f| f.contains('\n')),
        "bad-request: find is matched within one line; leave out the line break"
    );
    let wanted: Vec<usize> = (start..=end)
        .filter(|n| find.is_none_or(|f| lines[n - 1].contains(f)))
        .collect();
    head["lines"] = json!(lines.len());
    if find.is_some() {
        head["matches"] = json!(wanted.len());
    }
    // Room for the text, `next_line` and one `clipped` line number.
    let room = PAGE_CHARS.saturating_sub(chars(&head) + 100);
    let mut out = String::new();
    let mut used = 0;
    for &n in &wanted {
        let line = format!(
            "{}{n}→{}",
            if out.is_empty() { "" } else { "\n" },
            lines[n - 1]
        );
        let size = json_chars(&line);
        if used + size <= room {
            out.push_str(&line);
            used += size;
            continue;
        }
        if !out.is_empty() {
            head["next_line"] = json!(n);
            break;
        }
        // The line alone passes a page: show its start and go on after it.
        for character in line.chars() {
            used += json_chars(character.encode_utf8(&mut [0; 4]));
            if used > room {
                break;
            }
            out.push(character);
        }
        head["clipped"] = json!([n]);
        if let Some(next) = wanted.iter().find(|next| **next > n) {
            head["next_line"] = json!(next);
        }
        break;
    }
    head["text"] = json!(out);
    Ok(head)
}

/// Runs `studio source persist --pairs` on one script and returns its report. The pairs go in
/// over stdin and never reach disk or an argument list.
fn persist(
    root: &Path,
    studio_id: &str,
    path: &str,
    expected: &str,
    pairs: &[Pair],
) -> Result<Value> {
    let names = json!(paths::container_names(path)?).to_string();
    let mut child = Command::new(std::env::current_exe()?)
        .arg("--root")
        .arg(root)
        .args(["studio", "source", "persist", "--studio-id", studio_id])
        .args([
            "--path",
            &names,
            "--expected-digest",
            expected,
            "--pairs",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run `harness studio source persist`")?;
    let mut stdin = child.stdin.take().context("persist has no stdin")?;
    stdin.write_all(serde_json::to_string(pairs)?.as_bytes())?;
    drop(stdin);
    let out = child.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    if out.status.success() {
        return serde_json::from_str(&stdout).context("persist returned no report");
    }
    // `persist: REFUSED` or `persist: UNAVAILABLE`, a blank line, then the reason.
    let reason = stdout
        .split_once("\n\n")
        .map_or(stdout.as_ref(), |(_, reason)| reason);
    bail!(
        "{}",
        format!("{reason}{}", String::from_utf8_lossy(&out.stderr)).trim()
    )
}

#[tool_router(router = script_tools, vis = "pub(super)")]
impl Harness {
    /// Use to find text in the scripts of a Studio place, such as every use of a remote, tag or
    /// attribute name, instead of a Luau search or Studio's script_grep. Takes several
    /// plain-text queries or regular expressions in one call, limited to a folder with root, and
    /// skips vendored packages. Returns each matching line with its instance path and line for
    /// read_script, in pages with next_cursor. For a symbol's uses follow it with lsp_navigate.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<ScriptHits>()
    )]
    async fn search_scripts(&self, Parameters(input): Parameters<SearchScripts>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let args = json!({"place": place_name(&root, input.place, input.studio_id)?,
                              "queries": input.queries, "regex": input.regex, "root": input.root,
                              "context": input.context, "limit": input.limit,
                              "cursor": input.cursor, "vendored": input.vendored});
            reply::<ScriptHits>(lsp::query(&root, "search", args)?, false)
        })
        .await
    }

    /// Use to read a Studio script by instance path, whole, by line range or by plain-text
    /// search, including names that hold a dot such as LIVE.Combat. Returns numbered lines of
    /// the text the editor shows, marked `draft` when it differs from the stored source, in
    /// pages of at most 12,000 characters with the next line to ask for. During a playtest the
    /// last Edit snapshot answers, labeled `stale`.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<ScriptPage>()
    )]
    async fn read_script(&self, Parameters(input): Parameters<ReadScript>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let args = json!({"place": place_name(&root, input.place, input.studio_id)?,
                              "path": input.path, "start_line": input.start_line,
                              "end_line": input.end_line, "find": input.find});
            reply::<ScriptPage>(lsp::query(&root, "script", args)?, false)
        })
        .await
    }

    /// Use to edit one existing Studio script with find-and-replace pairs, including names that
    /// hold a dot such as LIVE.Combat. Each find must match exactly once; the pairs commit
    /// together as one undo step in stopped Edit, or nothing changes. Refuses a script with an
    /// open draft or a changed digest. Returns the new digest and the `check studio` result.
    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<ScriptEdit>()
    )]
    async fn edit_script(&self, Parameters(input): Parameters<EditScript>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let place = place_name(&root, input.place, input.studio_id)?;
            // One line of the script: its exact path, Studio, digest, draft and play state.
            let probe = json!({"place": place, "path": input.path, "end_line": 1});
            let script = lsp::query(&root, "script", probe)?;
            let text = |key: &str| script[key].as_str().unwrap_or_default();
            ensure!(
                script.get("stale").is_none(),
                "play-mode: {} is playing; stop the playtest before editing",
                text("place")
            );
            let expected = input.expected_digest.as_deref().unwrap_or(text("digest"));
            let report = persist(&root, text("studio_id"), text("path"), expected, &input.pairs)
                .map_err(|error| match script["draft"] == true {
                    true => anyhow!("{error:#}. The script has an open draft; commit or discard it in Studio, then retry"),
                    false => error,
                })?;
            let edit = json!({"place": script["place"], "path": report["path"],
                              "status": report["status"], "digest": report["digest"],
                              "checks": report["checks"]});
            reply::<ScriptEdit>(edit, false)
        })
        .await
    }
}
