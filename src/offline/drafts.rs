//! `inspect diff --studio --drafts`: compares each script's editor draft with its stored source
//! in one Studio call. Texts stay in memory and the result goes to stdout.
use super::pair::{line_hunks, Budget};
use crate::studio_link::{decode_reply, luau_request, StudioRpc};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::path::Path;

const DRAFTS_LUAU: &str = include_str!("drafts.luau");
/// Bytes of one reply, under the 100,000 characters that `execute_luau` returns.
const REPLY_BYTES: usize = 95 * 1024;

/// The mapped place to read: `named`, or the only one AGENTS.md lists.
fn place(root: &Path, named: Option<&str>) -> Result<(String, u64)> {
    let places = crate::studio::read_places_block(&root.join("AGENTS.md"))?;
    let known = || places.keys().cloned().collect::<Vec<_>>().join(", ");
    match (named, places.len()) {
        (_, 0) => bail!("no-places: AGENTS.md maps no place; map one with `harness studio map <Name>`"),
        (Some(name), _) => {
            let id = places
                .get(name)
                .with_context(|| format!("unknown-place: {name}; AGENTS.md places are {}", known()))?;
            Ok((name.to_string(), *id))
        }
        (None, 1) => Ok(places.into_iter().next().context("no-places")?),
        (None, _) => bail!("name the place with --place; AGENTS.md places are {}", known()),
    }
}

/// The changed lines of one side: `count` lines joined with newlines.
fn lines(text: &str, count: &Value) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }
    text.split('\n').map(str::to_string).collect()
}

/// Compares drafts with stored sources in the open Studio of `named`. `paths` limits the read to
/// scripts at or below those instance paths; `max_chars` bounds the hunk text. The second value
/// is false when a path does not resolve.
pub(super) fn compare(
    root: &Path,
    named: Option<&str>,
    paths: &[String],
    max_chars: usize,
) -> Result<(Value, bool)> {
    let paths: Vec<String> = paths
        .iter()
        .map(|path| crate::studio_write::container_path(path))
        .collect::<Result<_>>()?;
    let (name, place_id) = place(root, named)?;
    let mut rpc = StudioRpc::new(None, 60)?;
    let id = crate::studio_place::studio_for_place(&rpc.list_studios()?, &name, place_id)?;
    let request = json!({"paths": paths, "budget": REPLY_BYTES});
    let reply = rpc.call(
        "execute_luau",
        json!({"code": luau_request(DRAFTS_LUAU, &request), "datamodel_type": "Edit"}),
        Some(&id),
    )?;
    let reply = decode_reply(&reply)?;
    ensure!(
        reply["place_id"] == place_id,
        "wrong-place: the Studio no longer holds {name}"
    );
    let mut budget = Budget::new(max_chars);
    let mut complete = true;
    let mut items = Vec::new();
    let drafts = reply["drafts"].as_array().cloned().unwrap_or_default();
    for draft in &drafts {
        let mut item = json!({"path": draft["path"], "stored": draft["stored"], "draft": draft["draft"]});
        match (draft["stored_text"].as_str(), draft["draft_text"].as_str()) {
            (Some(stored), Some(text)) => {
                let (old, new) = (lines(stored, &draft["removed"]), lines(text, &draft["added"]));
                let first = draft["line"].as_u64().unwrap_or(1) as usize;
                let found = line_hunks(&old, &new, first, &mut budget);
                complete &= found.omitted_hunks == 0 && found.omitted_chars == 0;
                item["hunks"] = json!(found.hunks);
                item["omitted_hunks"] = json!(found.omitted_hunks);
                item["omitted_chars"] = json!(found.omitted_chars);
            }
            _ => {
                complete = false;
                item["removed"] = draft["removed"].clone();
                item["added"] = draft["added"].clone();
                item["omitted"] = json!(if draft["utf8"] == false {
                    "a source is not valid UTF-8"
                } else if drafts.len() > 1 {
                    "the changes do not fit in one Studio reply; name this script alone with --path"
                } else {
                    "the change does not fit in one Studio reply; read it in Studio"
                });
            }
        }
        items.push(item);
    }
    let differing = reply["differing"].as_u64().unwrap_or(0) as usize;
    complete &= items.len() == differing;
    let report = json!({
        "schema": "harness-studio-drafts-v1",
        "place": name,
        "place_id": place_id,
        "scripts": reply["checked"],
        "changed": differing,
        "omitted": differing.saturating_sub(items.len()),
        "missing": reply["missing"],
        "items": items,
        "preview_complete": complete,
    });
    let resolved = reply["missing"].as_array().is_none_or(Vec::is_empty);
    Ok((report, resolved))
}
