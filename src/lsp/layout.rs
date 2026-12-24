//! `layout`: one short row per script of a place, for `project_inspect`.
use super::{
    features::{self, Cx},
    page::{self, Page, PAGE_CHARS},
};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Symbol names one row lists; `symbols_total` counts them when there are more.
const ROW_SYMBOLS: usize = 40;

/// Lists the scripts at or under `args.root` with their line counts, and with `args.symbols`
/// their top-level names. `args.room` is the room the caller's result leaves for the answer.
pub fn list(args: &Value, cx: &Cx, vendored: &BTreeMap<String, String>) -> Result<Value> {
    let selected = cx.docs.select(args, vendored)?;
    let mut out = json!({});
    if selected.vendored_skipped > 0 {
        out["vendored_skipped"] = json!(selected.vendored_skipped);
    }
    let common = PAGE_CHARS - cx.room;
    let room = args["room"].as_u64().map_or(PAGE_CHARS, |room| room as usize);
    let room = room.saturating_sub(common);
    let page = Page { rows: usize::MAX, room };
    page::fill(&mut out, "scripts", selected.scripts.len(), args, page, |index| {
        let (path, doc) = selected.scripts[index];
        let mut row = json!({"path": path, "lines": features::line_count(&doc.text)});
        if args["symbols"] == true {
            let names: Vec<Value> = features::outline(cx, path)?
                .into_iter()
                .filter(|symbol| symbol.get("depth").is_none())
                .map(|symbol| symbol["name"].clone())
                .collect();
            row["symbols"] = json!(names[..names.len().min(ROW_SYMBOLS)]);
            if names.len() > ROW_SYMBOLS {
                row["symbols_total"] = json!(names.len());
            }
        }
        Ok(row)
    })?;
    Ok(out)
}
