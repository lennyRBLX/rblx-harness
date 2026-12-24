//! Explain MicroProfiler timer labels from the vendored scope reference, by label or by text.

use anyhow::{ensure, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

const SOURCE: &str = "tools/frame_census/reference/ALL-SCOPES.md";
const REFERENCE: &str = include_str!("../../../tools/frame_census/reference/ALL-SCOPES.md");
const MAX_ROWS: usize = 32;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScopeArgs {
    /// 1 to 32 exact timer labels from a capture, each 1 to 256 bytes; a leading `$` is ignored.
    #[schemars(length(min = 1, max = 32))]
    pub scopes: Option<Vec<String>>,
    /// Text to search for when you have no exact label, such as "physics step", 1 to 256 bytes.
    /// A scope matches when its name and explanation hold every word, in any case. Name matches
    /// come first.
    #[schemars(length(min = 1, max = 256))]
    pub query: Option<String>,
    /// With query: first match to return, one-based; pass the previous page's next_match.
    /// Default 1.
    #[schemars(range(min = 1))]
    pub start_match: Option<usize>,
    /// With query: matches to return, 1 to 32. Default 10.
    #[schemars(range(min = 1, max = 32))]
    pub limit: Option<usize>,
}

struct Entry {
    category: &'static str,
    /// One name, or several split by ` / `.
    label: &'static str,
    description: String,
    /// A title over other entries, not a scope.
    section: bool,
}

impl Entry {
    fn row(&self) -> Value {
        json!({"category": self.category, "description": self.description, "source": SOURCE})
    }
}

fn heading(line: &str) -> Option<&str> {
    line.strip_prefix("### ")
        .or_else(|| line.strip_prefix("## "))
}

/// Every heading and described bullet of the reference, in document order.
fn entries() -> Vec<Entry> {
    let lines: Vec<&'static str> = REFERENCE.lines().collect();
    let mut category = "";
    let mut entries = Vec::new();
    for (index, line) in lines.iter().copied().enumerate() {
        if let Some(group) = line.strip_prefix("# ") {
            category = group.split_once(" — ").map_or(group, |(_, name)| name);
        } else if let Some(label) = heading(line) {
            let below = &lines[index + 1..];
            let body = below
                .iter()
                .copied()
                .take_while(|line| {
                    let line = line.trim();
                    line != "---" && !line.starts_with('#') && !line.starts_with('<')
                })
                .collect::<Vec<_>>()
                .join("\n");
            let body = body.trim();
            entries.push(Entry {
                category,
                label,
                description: if body.is_empty() { label } else { body }.to_owned(),
                section: line.starts_with("## ")
                    && below
                        .iter()
                        .find(|line| line.starts_with('#'))
                        .is_some_and(|line| line.starts_with("### ")),
            });
        } else if let Some((label, description)) = line
            .strip_prefix("- `")
            .and_then(|line| line.split_once("` — "))
        {
            entries.push(Entry {
                category,
                label,
                description: description.to_owned(),
                section: false,
            });
        }
    }
    entries
}

fn label_matches(label: &str, names: &str) -> bool {
    fn normalize(value: &str) -> &str {
        let value = value.trim_matches('`').trim_start_matches('$');
        value.strip_suffix("()").unwrap_or(value)
    }
    let label = normalize(label);
    names.split(" / ").any(|part| {
        let part = normalize(part);
        part == label
            || part
                .strip_suffix("*Name*")
                .is_some_and(|prefix| label.starts_with(prefix) && label.len() > prefix.len())
    })
}

/// Scopes that hold every word of `query`: exact labels, then names, then explanations.
fn search<'a>(entries: &'a [Entry], query: &str) -> Vec<&'a Entry> {
    let lower = query.to_lowercase();
    let words: Vec<_> = lower.split_whitespace().collect();
    let mut found: Vec<_> = entries
        .iter()
        .filter(|entry| !entry.section)
        .filter_map(|entry| {
            let name = entry.label.to_lowercase();
            let text = entry.description.to_lowercase();
            let rank = if label_matches(query, entry.label) || label_matches(&lower, &name) {
                0
            } else if words.iter().all(|word| name.contains(word)) {
                1
            } else if words
                .iter()
                .all(|word| name.contains(word) || text.contains(word))
            {
                2
            } else {
                return None;
            };
            Some((rank, entry))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, entry)| entry).collect()
}

/// One row per exact label, and one page of the scopes that match a search text.
pub(crate) fn report(input: ScopeArgs) -> Result<Value> {
    ensure!(
        input.scopes.is_some() || input.query.is_some(),
        "supply scopes with exact timer labels, or query with text to search for"
    );
    let entries = entries();
    let mut report = json!({});
    if let Some(scopes) = input.scopes {
        ensure!(
            (1..=MAX_ROWS).contains(&scopes.len()),
            "supply 1 to 32 scope names"
        );
        let mut rows = Vec::new();
        for scope in scopes {
            ensure!(
                !scope.trim().is_empty() && scope.len() <= 256,
                "scope names must be 1 to 256 bytes"
            );
            let entry = entries
                .iter()
                .find(|entry| label_matches(&scope, entry.label));
            let mut row = entry.map_or_else(|| json!({}), Entry::row);
            row["known"] = json!(entry.is_some());
            row["scope"] = json!(scope);
            rows.push(row);
        }
        report["scopes"] = json!(rows);
    }
    if let Some(query) = input.query {
        let query = query.trim().trim_start_matches('$');
        let start = input.start_match.unwrap_or(1);
        let limit = input.limit.unwrap_or(10);
        ensure!(
            !query.is_empty() && query.len() <= 256,
            "query must be 1 to 256 bytes"
        );
        ensure!(
            start > 0 && (1..=MAX_ROWS).contains(&limit),
            "start_match must be positive and limit must be 1 to 32"
        );
        let found = search(&entries, query);
        let page: Vec<_> = found
            .iter()
            .skip(start - 1)
            .take(limit)
            .map(|entry| {
                let mut row = entry.row();
                row["scope"] = json!(entry.label.replace('`', ""));
                row
            })
            .collect();
        let next = start.saturating_add(page.len());
        report["match_count"] = json!(found.len());
        if !page.is_empty() && next <= found.len() {
            report["next_match"] = json!(next);
        }
        report["matches"] = json!(page);
    }
    Ok(report)
}
