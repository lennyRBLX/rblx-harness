//! `search`: finds text in the open documents of a place, across scripts. Results hold script
//! text, so they return inline in pages.
use super::{
    docs::Docs,
    page::{self, Page, PAGE_CHARS},
};
use anyhow::{anyhow, ensure, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::{collections::BTreeMap, ops::Range};

const MAX_QUERIES: usize = 16;
const MAX_QUERY_CHARS: usize = 200;
const MAX_CONTEXT: usize = 20;
/// Longest line shown, in characters. A longer one is cut around its first match.
const LINE_CHARS: usize = 300;

enum Matcher<'q> {
    Text(&'q str),
    Regex(Regex),
}

impl Matcher<'_> {
    fn find(&self, line: &str) -> Option<Range<usize>> {
        match self {
            Matcher::Text(text) => line.find(text).map(|at| at..at + text.len()),
            Matcher::Regex(regex) => regex.find(line).map(|m| m.range()),
        }
    }
}

/// One matching line of a script.
struct Hit {
    script: usize,
    /// 0-based.
    line: usize,
    /// Indexes of the queries that match the line.
    queries: Vec<usize>,
    /// Where the first match starts, in bytes.
    start: usize,
}

/// Answers a `search` query from `docs`. `head` holds the result fields that name the place;
/// `vendored` are the vendored module paths, whose scripts stay out unless `args` asks.
pub fn run(
    args: &Value,
    docs: &Docs,
    mut head: Value,
    vendored: &BTreeMap<String, String>,
) -> Result<Value> {
    let queries: Vec<&str> = args["queries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    ensure!(
        (1..=MAX_QUERIES).contains(&queries.len())
            && args["queries"].as_array().map(Vec::len) == Some(queries.len()),
        "bad-request: queries takes 1 to {MAX_QUERIES} strings"
    );
    let matchers = queries
        .iter()
        .map(|query| matcher(query, args["regex"] == true))
        .collect::<Result<Vec<_>>>()?;
    let context = args["context"].as_u64().unwrap_or(0) as usize;
    ensure!(
        context <= MAX_CONTEXT,
        "bad-request: context is at most {MAX_CONTEXT} lines"
    );
    let selected = docs.select(args, vendored)?;
    let mut scripts = Vec::new();
    let mut hits = Vec::new();
    let mut matches = vec![0usize; queries.len()];
    for (path, doc) in &selected.scripts {
        let lines: Vec<&str> = doc.text.lines().collect();
        let before = hits.len();
        for (line, text) in lines.iter().enumerate() {
            let found: Vec<(usize, usize)> = matchers
                .iter()
                .enumerate()
                .filter_map(|(query, m)| Some((query, m.find(text)?.start)))
                .collect();
            if let Some(start) = found.iter().map(|(_, start)| *start).min() {
                for (query, _) in &found {
                    matches[*query] += 1;
                }
                hits.push(Hit {
                    script: scripts.len(),
                    line,
                    queries: found.into_iter().map(|(query, _)| query).collect(),
                    start,
                });
            }
        }
        if hits.len() > before {
            scripts.push((*path, lines));
        }
    }
    head["searched"] = json!(selected.scripts.len());
    if selected.vendored_skipped > 0 {
        head["vendored_skipped"] = json!(selected.vendored_skipped);
    }
    head["queries"] = queries
        .iter()
        .zip(&matches)
        .map(|(query, lines)| json!({"query": query, "lines": lines}))
        .collect();
    let limit = args["limit"].as_u64().unwrap_or(100).clamp(1, 500) as usize;
    let page = Page {
        rows: limit,
        room: PAGE_CHARS,
    };
    page::fill(&mut head, "hits", hits.len(), args, page, |index| {
        let hit = &hits[index];
        let (path, lines) = &scripts[hit.script];
        let (text, clipped) = excerpt(lines[hit.line], hit.start);
        let mut row = json!({"path": path, "line": hit.line + 1, "text": text});
        if clipped {
            row["clipped"] = json!(true);
        }
        if queries.len() > 1 {
            row["queries"] = hit.queries.iter().map(|query| queries[*query]).collect();
        }
        if context > 0 {
            row["before"] = json!(numbered(lines, hit.line.saturating_sub(context)..hit.line));
            let end = lines.len().min(hit.line + 1 + context);
            row["after"] = json!(numbered(lines, hit.line + 1..end));
        }
        Ok(row)
    })?;
    Ok(head)
}

fn matcher(query: &str, regex: bool) -> Result<Matcher<'_>> {
    ensure!(!query.is_empty(), "bad-request: a query is empty");
    ensure!(
        query.chars().count() <= MAX_QUERY_CHARS,
        "bad-request: a query is at most {MAX_QUERY_CHARS} characters"
    );
    ensure!(
        !query.contains('\n'),
        "bad-request: a query is matched within one line; leave out the line break"
    );
    if !regex {
        return Ok(Matcher::Text(query));
    }
    let pattern = Regex::new(query)
        .map_err(|error| anyhow!("bad-request: {query:?} is not a regular expression: {error}"))?;
    Ok(Matcher::Regex(pattern))
}

/// `line`, or `LINE_CHARS` of it around byte `start` when it is longer, and whether it was cut.
fn excerpt(line: &str, start: usize) -> (String, bool) {
    let total = line.chars().count();
    if total <= LINE_CHARS {
        return (line.to_string(), false);
    }
    let at = line[..start].chars().count();
    let first = at.saturating_sub(LINE_CHARS / 3).min(total - LINE_CHARS);
    let shown: String = line.chars().skip(first).take(LINE_CHARS).collect();
    let lead = if first > 0 { "…" } else { "" };
    let tail = if first + LINE_CHARS < total { "…" } else { "" };
    (format!("{lead}{shown}{tail}"), true)
}

/// Lines `range` of a script in the `<number>→<text>` form `read_script` returns.
fn numbered(lines: &[&str], range: Range<usize>) -> String {
    range
        .map(|line| format!("{}→{}", line + 1, excerpt(lines[line], 0).0))
        .collect::<Vec<_>>()
        .join("\n")
}
