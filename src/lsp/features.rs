//! Language-server features for the agent tools. Inputs name scripts by instance path with
//! 1-based line and column (Unicode characters); outputs do the same and never carry URIs.
use super::docs::Docs;
use super::names::{self, Name};
use super::page::{self, Page};
use super::paths;
use super::server::LspChild;
use crate::studio_link::{BatchEntry, BatchResult, BatchStatus};
use anyhow::{anyhow, bail, ensure, Result};
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::Arc,
};

pub struct Cx<'a> {
    pub server: &'a LspChild,
    pub docs: &'a mut Docs,
    pub root: &'a Path,
    /// Writes a script batch to Studio in one commit.
    pub write: &'a mut dyn FnMut(&[BatchEntry]) -> Result<BatchResult>,
    /// Each script's digest and text at the session baseline, when one is held. Diagnostics
    /// mark each row `new` against the diagnostics of the baseline texts.
    pub baseline: Option<&'a BTreeMap<String, (String, Arc<str>)>>,
    /// Characters a paged result may take beside the fields every answer carries.
    pub room: usize,
}

const SYMBOL_KINDS: [&str; 26] = [
    "file",
    "module",
    "namespace",
    "package",
    "class",
    "method",
    "property",
    "field",
    "constructor",
    "enum",
    "interface",
    "function",
    "variable",
    "constant",
    "string",
    "number",
    "boolean",
    "array",
    "object",
    "key",
    "null",
    "enum_member",
    "struct",
    "event",
    "operator",
    "type_parameter",
];
const COMPLETION_KINDS: [&str; 25] = [
    "text",
    "method",
    "function",
    "constructor",
    "field",
    "variable",
    "class",
    "interface",
    "module",
    "property",
    "unit",
    "value",
    "enum",
    "keyword",
    "snippet",
    "color",
    "file",
    "reference",
    "folder",
    "enum_member",
    "constant",
    "struct",
    "event",
    "operator",
    "type_parameter",
];
const SEVERITIES: [&str; 4] = ["error", "warning", "information", "hint"];

fn kind_name(table: &[&str], kind: &Value) -> Value {
    kind.as_u64()
        .and_then(|k| table.get((k as usize).wrapping_sub(1)))
        .map_or(Value::Null, |name| json!(name))
}

pub fn run(tool: &str, args: &Value, cx: &mut Cx) -> Result<Value> {
    let resolved = resolve_paths(args, cx.docs)?;
    let args = &resolved;
    match tool {
        "diagnostics" => diagnostics(args, cx),
        "symbols" => symbols(args, cx),
        "navigate" => navigate(args, cx),
        "inspect" => inspect(args, cx),
        "edit" => edit(args, cx),
        other => bail!("unknown-tool: {other}"),
    }
}

/// Rewrites `path` and `paths` to the open documents' instance paths: a JSON array, a `/` path
/// or an unambiguous dot path.
fn resolve_paths(args: &Value, docs: &Docs) -> Result<Value> {
    let mut out = args.clone();
    let one = |text: &str| -> Result<String> {
        match paths::parse_spec(text)? {
            paths::PathSpec::Exact(path) => Ok(path),
            spec => {
                paths::resolve(&spec, docs.paths()).map_err(|e| anyhow!("bad-path: {e:#}"))
            }
        }
    };
    if let Some(text) = args["path"].as_str() {
        out["path"] = json!(one(text)?);
    }
    if let Some(list) = args["paths"].as_array() {
        let mut resolved = Vec::new();
        for item in list {
            let text = item.as_str().ok_or_else(|| anyhow!("bad-request: paths holds strings"))?;
            resolved.push(json!(one(text)?));
        }
        out["paths"] = json!(resolved);
    }
    Ok(out)
}

fn str_arg<'v>(args: &'v Value, key: &str) -> Option<&'v str> {
    args[key].as_str()
}

fn usize_arg(args: &Value, key: &str) -> Option<usize> {
    args[key].as_u64().map(|v| v as usize)
}

fn limit(args: &Value, default: usize, max: usize) -> usize {
    usize_arg(args, "limit").unwrap_or(default).clamp(1, max)
}

fn kind_arg<'v>(args: &'v Value, allowed: &[&str]) -> Result<&'v str> {
    let kind = str_arg(args, "kind").ok_or_else(|| anyhow!("bad-request: kind is required"))?;
    ensure!(
        allowed.contains(&kind),
        "bad-request: kind {kind} is not one of {}",
        allowed.join(", ")
    );
    Ok(kind)
}

fn path_arg(args: &Value) -> Result<&str> {
    str_arg(args, "path").ok_or_else(|| anyhow!("bad-request: path is required"))
}

struct Target {
    path: String,
    uri: String,
    /// 1-based line and column.
    at: (usize, usize),
    position: Value,
    /// The name the position stands on, for the result.
    name: Option<Value>,
}

/// The target at a 1-based line and column of `path`.
fn target_at(path: &str, at: (usize, usize), name: Option<Value>, cx: &Cx) -> Result<Target> {
    let (l, c) = paths::to_lsp(&cx.docs.script(path)?.text, at.0, at.1)?;
    Ok(Target {
        path: path.to_string(),
        uri: paths::script_uri(cx.root, path),
        at,
        position: json!({"line": l, "character": c}),
        name,
    })
}

/// The position `line` and `column` give.
fn target(args: &Value, cx: &Cx) -> Result<Target> {
    let path = path_arg(args)?;
    cx.docs.script(path)?;
    let line = usize_arg(args, "line").ok_or_else(|| anyhow!("bad-request: line is required"))?;
    let column =
        usize_arg(args, "column").ok_or_else(|| anyhow!("bad-request: column is required"))?;
    target_at(path, (line, column), None, cx)
}

/// The name `name` gives, on `line` or, without one, at its declaration in the script. The
/// result row lists the columns of its other uses on that line under `also`.
fn find_name<'t>(args: &Value, text: &'t str, cx: &Cx) -> Result<Option<(Name<'t>, Value)>> {
    let Some(name) = str_arg(args, "name") else {
        return Ok(None);
    };
    ensure!(
        args["column"].is_null(),
        "bad-request: pass name or column, not both"
    );
    let (found, others) = match usize_arg(args, "line") {
        Some(line) => names::on_line(text, line, name)?,
        None => (names::declared(text, name, &outline(cx, path_arg(args)?)?)?, vec![]),
    };
    let mut row = found.row();
    if !others.is_empty() {
        row["also"] = json!(others);
    }
    Ok(Some((found, row)))
}

/// The name a call points at: by `name`, or by `line` and `column`, which must stand on one.
fn name_target(args: &Value, cx: &Cx) -> Result<Target> {
    let path = path_arg(args)?;
    let text = Arc::clone(&cx.docs.script(path)?.text);
    if let Some((name, row)) = find_name(args, &text, cx)? {
        return target_at(path, (name.line, name.column), Some(row), cx);
    }
    let (Some(line), Some(column)) = (usize_arg(args, "line"), usize_arg(args, "column")) else {
        bail!("bad-request: pass name, name with line, or line with column")
    };
    let name = names::at(&text, line, column)?;
    target_at(path, (line, column), Some(name.row()), cx)
}

/// A range in script coordinates, or in raw 1-based LSP units for a file that is not a script.
fn span(cx: &Cx, uri: &str, range: &Value) -> Value {
    let get = |end: &str, key: &str| range[end][key].as_u64().unwrap_or(0) as u32;
    let (sl, sc, el, ec) = (
        get("start", "line"),
        get("start", "character"),
        get("end", "line"),
        get("end", "character"),
    );
    match paths::instance_path_of(cx.root, uri).and_then(|p| cx.docs.open.get(&p).map(|d| (p, d))) {
        Some((path, doc)) => {
            let (line, column) = paths::from_lsp(&doc.text, sl, sc);
            let (end_line, end_column) = paths::from_lsp(&doc.text, el, ec);
            let excerpt: String = paths::line_text(&doc.text, sl as usize)
                .unwrap_or("")
                .trim()
                .chars()
                .take(160)
                .collect();
            json!({"path": path, "line": line, "column": column, "end_line": end_line,
                   "end_column": end_column, "excerpt": excerpt})
        }
        None => {
            let name = paths::instance_path_of(cx.root, uri).unwrap_or_else(|| {
                uri.rsplit('/')
                    .next()
                    .and_then(|n| paths::decode_path(n).ok())
                    .unwrap_or_default()
            });
            json!({"external": name, "line": sl + 1, "column": sc + 1,
                   "end_line": el + 1, "end_column": ec + 1})
        }
    }
}

fn line_range(cx: &Cx, path: &str, range: &Value) -> Value {
    span(cx, &paths::script_uri(cx.root, path), range)
}

fn locations(cx: &Cx, result: &Value, max: usize) -> (Vec<Value>, usize) {
    let items: Vec<&Value> = match result {
        Value::Array(items) => items.iter().collect(),
        Value::Null => vec![],
        single => vec![single],
    };
    let total = items.len();
    let out = items
        .into_iter()
        .take(max)
        .map(|item| {
            if let Some(uri) = item["targetUri"].as_str() {
                let range = if item["targetSelectionRange"].is_object() {
                    &item["targetSelectionRange"]
                } else {
                    &item["targetRange"]
                };
                span(cx, uri, range)
            } else {
                span(cx, item["uri"].as_str().unwrap_or(""), &item["range"])
            }
        })
        .collect();
    (out, total)
}

// ---- diagnostics ----

fn pull(cx: &Cx, path: &str) -> Result<Vec<Value>> {
    let result = cx.server.request(
        "textDocument/diagnostic",
        json!({"textDocument": {"uri": paths::script_uri(cx.root, path)}}),
    )?;
    Ok(result["items"].as_array().cloned().unwrap_or_default())
}

fn diagnostic_row(cx: &Cx, path: &str, item: &Value) -> Value {
    let mut row = line_range(cx, path, &item["range"]);
    let object = row.as_object_mut().unwrap();
    object.remove("excerpt");
    object.insert("severity".into(), kind_name(&SEVERITIES, &item["severity"]));
    object.insert("code".into(), item["code"].clone());
    object.insert("message".into(), item["message"].clone());
    row
}

/// Match key of one diagnostic: script, code (or severity) and normalized line text.
fn diagnostic_key(path: &str, text: &str, item: &Value) -> (String, String, String) {
    let code = match &item["code"] {
        Value::Null => item["severity"].to_string(),
        code => code.to_string(),
    };
    let line = item["range"]["start"]["line"].as_u64().unwrap_or(0) as usize;
    (path.to_string(), code, paths::normalized_line(text, line))
}

/// Diagnostics of `paths` with every script changed since the baseline set back to its
/// baseline text, as match keys with counts. The documents are restored before returning.
fn baseline_keys(
    cx: &mut Cx,
    baseline: &BTreeMap<String, (String, Arc<str>)>,
    paths: &[String],
) -> Result<HashMap<(String, String, String), usize>> {
    let changed: Vec<String> = cx
        .docs
        .open
        .iter()
        .filter(|(path, doc)| baseline.get(*path).is_some_and(|(digest, _)| *digest != doc.digest))
        .map(|(path, _)| path.clone())
        .collect();
    let swap = |cx: &mut Cx, path: &str, text: &str| -> Result<()> {
        let doc = cx.docs.open.get_mut(path).expect("open document");
        doc.version += 1;
        cx.server.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": paths::script_uri(cx.root, path), "version": doc.version},
                "contentChanges": [{"text": text}]
            }),
        )
    };
    let mut swapped = Vec::new();
    let mut pulled = (|| -> Result<HashMap<(String, String, String), usize>> {
        for path in &changed {
            swap(cx, path, &baseline[path].1)?;
            swapped.push(path.clone());
        }
        let mut keys = HashMap::new();
        for path in paths {
            let Some((_, text)) = baseline.get(path) else {
                continue;
            };
            for item in pull(cx, path)? {
                *keys.entry(diagnostic_key(path, text, &item)).or_insert(0) += 1;
            }
        }
        Ok(keys)
    })();
    for path in &swapped {
        let text = Arc::clone(&cx.docs.open[path].text);
        if let Err(error) = swap(cx, path, &text) {
            pulled = Err(error);
        }
    }
    pulled
}

fn diagnostics(args: &Value, cx: &mut Cx) -> Result<Value> {
    let max = limit(args, 100, 500);
    let new_only = args["new_only"] == true;
    let explicit: Option<Vec<String>> = args["paths"].as_array().map(|paths| {
        paths
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    });
    let paths: Vec<String> = match &explicit {
        Some(paths) => {
            for path in paths {
                cx.docs.script(path)?;
            }
            paths.clone()
        }
        None => cx.docs.open.keys().cloned().collect(),
    };
    let mut current = Vec::new();
    for path in &paths {
        for item in pull(cx, path)? {
            current.push((path.clone(), item));
        }
    }
    let unchanged = |baseline: &BTreeMap<String, (String, Arc<str>)>| {
        cx.docs
            .open
            .iter()
            .all(|(path, doc)| baseline.get(path).is_none_or(|(digest, _)| *digest == doc.digest))
    };
    let mut old = match cx.baseline {
        // Nothing changed since the baseline: every current diagnostic is old.
        Some(baseline) if unchanged(baseline) => {
            let mut keys = HashMap::new();
            for (path, item) in &current {
                if baseline.contains_key(path) {
                    let key = diagnostic_key(path, &cx.docs.open[path].text, item);
                    *keys.entry(key).or_insert(0) += 1;
                }
            }
            Some(keys)
        }
        Some(baseline) => Some(baseline_keys(cx, baseline, &paths)?),
        None => None,
    };
    let (mut errors, mut warnings, mut total) = (0, 0, 0);
    let (mut new_errors, mut old_errors, mut old_total) = (0, 0, 0);
    let mut items = Vec::new();
    for (path, item) in &current {
        let is_error = item["severity"].as_u64() == Some(1);
        total += 1;
        match item["severity"].as_u64() {
            Some(1) => errors += 1,
            Some(2) => warnings += 1,
            _ => {}
        }
        let new = match old.as_mut() {
            Some(old) => {
                let key = diagnostic_key(path, &cx.docs.open[path].text, item);
                match old.get_mut(&key) {
                    Some(count) if *count > 0 => {
                        *count -= 1;
                        false
                    }
                    _ => true,
                }
            }
            None => true,
        };
        if new {
            new_errors += usize::from(is_error);
        } else {
            old_errors += usize::from(is_error);
            old_total += 1;
        }
        if items.len() < max && (new || !new_only) {
            let mut row = diagnostic_row(cx, path, item);
            if cx.baseline.is_some() {
                row["new"] = json!(new);
            }
            items.push(row);
        }
    }
    let shown = if new_only { total - old_total } else { total };
    let mut out = json!({
        "status": if total == 0 { "clean" } else { "diagnostics" },
        "checked": paths.len(),
        "errors": errors,
        "warnings": warnings,
        "total": total,
        "new_errors": new_errors,
        "truncated": shown > items.len(),
        "items": items,
    });
    out["baseline"] = if cx.baseline.is_some() {
        json!({"status": "held", "errors": old_errors, "findings": old_total})
    } else {
        json!({"status": "none"})
    };
    if new_only {
        out["new_only"] = json!(true);
    }
    if explicit.is_none() && !cx.docs.ambiguous.is_empty() {
        out["ambiguous"] = json!(cx.docs.ambiguous);
    }
    Ok(out)
}

// ---- symbols ----

fn symbol_row(cx: &Cx, item: &Value, container: Option<&str>, depth: usize) -> Value {
    let mut row = if let Some(uri) = item["location"]["uri"].as_str() {
        if item["location"]["range"].is_object() {
            span(cx, uri, &item["location"]["range"])
        } else {
            json!({"path": paths::instance_path_of(cx.root, uri)})
        }
    } else {
        Value::Object(Map::new())
    };
    let object = row.as_object_mut().unwrap();
    object.insert("name".into(), item["name"].clone());
    object.insert("kind".into(), kind_name(&SYMBOL_KINDS, &item["kind"]));
    if let Some(detail) = item["detail"].as_str().filter(|d| !d.is_empty()) {
        object.insert("detail".into(), json!(detail));
    }
    let container = container
        .map(str::to_string)
        .or_else(|| item["containerName"].as_str().map(str::to_string));
    if let Some(container) = container.filter(|c| !c.is_empty()) {
        object.insert("container".into(), json!(container));
    }
    if depth > 0 {
        object.insert("depth".into(), json!(depth));
    }
    row
}

fn flatten(
    cx: &Cx,
    path: &str,
    items: &[Value],
    container: Option<&str>,
    depth: usize,
    out: &mut Vec<Value>,
) {
    for item in items {
        if item["selectionRange"].is_object() || item["children"].is_array() {
            let mut row = line_range(cx, path, &item["range"]);
            let selection = line_range(cx, path, &item["selectionRange"]);
            row["line"] = selection["line"].clone();
            row["column"] = selection["column"].clone();
            let base = symbol_row(cx, item, container, depth);
            for (k, v) in base.as_object().unwrap() {
                row[k] = v.clone();
            }
            row.as_object_mut().unwrap().remove("excerpt");
            out.push(row);
            if let Some(children) = item["children"].as_array() {
                flatten(cx, path, children, item["name"].as_str(), depth + 1, out);
            }
        } else {
            out.push(symbol_row(cx, item, container, depth));
        }
    }
}

/// Every document symbol of a script, outermost first: name, kind, line, column and end line,
/// with `container` and `depth` for a nested one.
pub fn outline(cx: &Cx, path: &str) -> Result<Vec<Value>> {
    cx.docs.script(path)?;
    let result = cx.server.request(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": paths::script_uri(cx.root, path)}}),
    )?;
    let mut out = Vec::new();
    let items = result.as_array().map_or(&[][..], Vec::as_slice);
    flatten(cx, path, items, None, 0, &mut out);
    Ok(out)
}

/// The outline of one script in short rows, paged: functions, types and top-level names, or
/// with `all` every symbol.
fn document_outline(args: &Value, cx: &Cx) -> Result<Value> {
    let path = path_arg(args)?;
    let mut rows = outline(cx, path)?;
    if args["all"] != true {
        rows.retain(|row| row.get("depth").is_none() || row["kind"] != "variable");
    }
    for row in &mut rows {
        if let Some(row) = row.as_object_mut() {
            row.retain(|key, _| {
                ["name", "kind", "line", "end_line", "container", "depth"].contains(&key.as_str())
            });
            if row.get("end_line") == row.get("line") {
                row.remove("end_line");
            }
        }
    }
    let mut out = json!({"kind": "document", "path": path});
    let page = Page {
        rows: limit(args, 500, 500),
        room: cx.room,
    };
    page::fill(&mut out, "items", rows.len(), args, page, |index| Ok(rows[index].clone()))?;
    Ok(out)
}

fn symbols(args: &Value, cx: &mut Cx) -> Result<Value> {
    let kind = kind_arg(args, &["workspace", "document", "folding"])?;
    if kind == "document" {
        return document_outline(args, cx);
    }
    let max = limit(args, 100, 500);
    let rows: Vec<Value> = match kind {
        "workspace" => {
            let query = str_arg(args, "query").unwrap_or("");
            let result = cx
                .server
                .request("workspace/symbol", json!({"query": query}))?;
            // The server indexes declarations, not script names: a module whose table is a
            // local named otherwise is found only by its instance name.
            let mut rows = script_rows(cx.docs, query);
            rows.extend(
                result
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|item| symbol_row(cx, item, None, 0))
                    .filter(|row| row["path"].is_string()),
            );
            rows
        }
        _ => {
            let path = path_arg(args)?;
            cx.docs.script(path)?;
            let result = cx.server.request(
                "textDocument/foldingRange",
                json!({"textDocument": {"uri": paths::script_uri(cx.root, path)}}),
            )?;
            result
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| {
                    json!({
                        "line": r["startLine"].as_u64().unwrap_or(0) + 1,
                        "end_line": r["endLine"].as_u64().unwrap_or(0) + 1,
                        "kind": r["kind"],
                    })
                })
                .collect()
        }
    };
    let total = rows.len();
    Ok(json!({
        "kind": kind,
        "total": total,
        "truncated": total > max,
        "items": rows.into_iter().take(max).collect::<Vec<_>>(),
    }))
}

/// A raw instance name from its `%XX`-escaped path segment.
fn unescape(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = segment.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Lines in a script's text.
pub fn line_count(text: &str) -> usize {
    text.lines().count()
}

/// One row per open script whose name contains `query`, ignoring case, with its line count.
/// An empty query matches no script.
fn script_rows(docs: &Docs, query: &str) -> Vec<Value> {
    if query.is_empty() {
        return Vec::new();
    }
    let needle = query.to_lowercase();
    docs.open
        .iter()
        .filter_map(|(path, doc)| {
            let name = path.rsplit('/').next().unwrap_or(path);
            let decoded = unescape(name);
            decoded.to_lowercase().contains(&needle).then(|| {
                let kind = if doc.class_name == "ModuleScript" { "module" } else { "file" };
                json!({"path": path, "line": 1, "column": 1, "name": decoded, "kind": kind,
                       "detail": doc.class_name, "lines": line_count(&doc.text)})
            })
        })
        .collect()
}

// ---- navigate ----

fn call_item(cx: &Cx, item: &Value) -> Value {
    let uri = item["uri"].as_str().unwrap_or("");
    let mut row = span(cx, uri, &item["selectionRange"]);
    row["name"] = item["name"].clone();
    row["kind"] = kind_name(&SYMBOL_KINDS, &item["kind"]);
    if let Some(detail) = item["detail"].as_str().filter(|d| !d.is_empty()) {
        row["detail"] = json!(detail);
    }
    row
}

fn navigate(args: &Value, cx: &mut Cx) -> Result<Value> {
    let kind = kind_arg(
        args,
        &[
            "definition",
            "type_definition",
            "references",
            "incoming_calls",
            "outgoing_calls",
            "links",
        ],
    )?;
    let max = limit(args, 100, 500);
    if kind == "links" {
        let path = path_arg(args)?;
        cx.docs.script(path)?;
        let result = cx.server.request(
            "textDocument/documentLink",
            json!({"textDocument": {"uri": paths::script_uri(cx.root, path)}}),
        )?;
        let rows: Vec<Value> = result
            .as_array()
            .into_iter()
            .flatten()
            .map(|link| {
                let mut row = line_range(cx, path, &link["range"]);
                if let Some(target) = link["target"].as_str() {
                    match paths::instance_path_of(cx.root, target.split('#').next().unwrap_or("")) {
                        Some(p) => row["target_path"] = json!(p),
                        None => row["target"] = json!(target),
                    }
                }
                row
            })
            .collect();
        let total = rows.len();
        return Ok(
            json!({"kind": kind, "total": total, "truncated": total > max,
                         "items": rows.into_iter().take(max).collect::<Vec<_>>()}),
        );
    }
    let at = name_target(args, cx)?;
    let document = json!({"uri": at.uri});
    if kind == "incoming_calls" || kind == "outgoing_calls" {
        let prepared = cx.server.request(
            "textDocument/prepareCallHierarchy",
            json!({"textDocument": document, "position": at.position}),
        )?;
        let Some(item) = prepared.as_array().and_then(|a| a.first()).cloned() else {
            return Ok(
                json!({"kind": kind, "at": at.name, "item": null, "total": 0, "truncated": false,
                       "items": []}),
            );
        };
        let method = if kind == "incoming_calls" {
            "callHierarchy/incomingCalls"
        } else {
            "callHierarchy/outgoingCalls"
        };
        let calls = cx.server.request(method, json!({"item": item}))?;
        let rows: Vec<Value> = calls
            .as_array()
            .into_iter()
            .flatten()
            .map(|call| {
                let (other, ranges_uri) = if kind == "incoming_calls" {
                    (&call["from"], call["from"]["uri"].as_str().unwrap_or(""))
                } else {
                    (&call["to"], item["uri"].as_str().unwrap_or(""))
                };
                let mut row = call_item(cx, other);
                row["calls_at"] = Value::Array(
                    call["fromRanges"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|r| {
                            let mut s = span(cx, ranges_uri, r);
                            if let Some(o) = s.as_object_mut() {
                                o.remove("excerpt");
                            }
                            s
                        })
                        .collect(),
                );
                row
            })
            .collect();
        let total = rows.len();
        return Ok(
            json!({"kind": kind, "at": at.name, "item": call_item(cx, &item), "total": total,
                         "truncated": total > max,
                         "items": rows.into_iter().take(max).collect::<Vec<_>>()}),
        );
    }
    let (method, mut params) = match kind {
        "definition" => ("textDocument/definition", json!({})),
        "type_definition" => ("textDocument/typeDefinition", json!({})),
        _ => (
            "textDocument/references",
            json!({"context": {"includeDeclaration": true}}),
        ),
    };
    params["textDocument"] = document;
    params["position"] = at.position;
    let result = cx.server.request(method, params)?;
    let (items, total) = locations(cx, &result, max);
    Ok(
        json!({"kind": kind, "path": at.path, "at": at.name, "total": total, "truncated": total > items.len(),
              "items": items}),
    )
}

// ---- inspect ----

fn markup(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().map(markup).collect::<Vec<_>>().join("\n"),
        Value::Object(o) => o
            .get("value")
            .and_then(Value::as_str)
            .map(|v| match o.get("language").and_then(Value::as_str) {
                Some(lang) => format!("```{lang}\n{v}\n```"),
                None => v.to_string(),
            })
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn line_window(args: &Value, text: &str) -> Result<(u32, u32)> {
    let lines = text.split('\n').count();
    let first = usize_arg(args, "line").unwrap_or(1).max(1);
    let last = usize_arg(args, "end_line")
        .unwrap_or(lines)
        .clamp(first, lines.max(first));
    ensure!(
        first <= lines,
        "bad-position: line {first} is past the end ({lines} lines)"
    );
    Ok(((first - 1) as u32, last as u32))
}

fn identifier_prefix(text: &str, line: usize, column: usize) -> String {
    let content = paths::line_text(text, line - 1).unwrap_or("");
    let before: Vec<char> = content.chars().take(column - 1).collect();
    let start = before
        .iter()
        .rposition(|c| !(c.is_alphanumeric() || *c == '_'))
        .map_or(0, |i| i + 1);
    before[start..].iter().collect()
}

/// Where signature help or completion is asked: the given column, just inside the call to
/// `name` on `line`, or for completion the end of `name`.
fn spot(kind: &str, args: &Value, text: &str, cx: &Cx) -> Result<Target> {
    let signature = kind == "signature_help";
    ensure!(
        !signature || args["name"].is_null() || !args["line"].is_null(),
        "bad-request: signature_help needs the line of a call to name; hover shows a declaration's signature"
    );
    let Some((name, row)) = find_name(args, text, cx)? else {
        return target(args, cx);
    };
    let at = if signature {
        names::call_position(text, &name).ok_or_else(|| {
            anyhow!("bad-position: line {} does not call {}; pass the line of a call", name.line, name.text)
        })?
    } else {
        (name.line, name.column + name.text.len())
    };
    target_at(path_arg(args)?, at, Some(row), cx)
}

fn inspect(args: &Value, cx: &mut Cx) -> Result<Value> {
    let kind = kind_arg(
        args,
        &[
            "hover",
            "signature_help",
            "inlay_hints",
            "completion",
            "colors",
            "semantic_tokens",
        ],
    )?;
    let max = limit(args, 50, 500);
    let path = path_arg(args)?.to_string();
    let text = cx.docs.script(&path)?.text.clone();
    let uri = paths::script_uri(cx.root, &path);
    let document = json!({"uri": uri});
    match kind {
        "hover" | "signature_help" | "completion" => {
            let at = match kind {
                "hover" => name_target(args, cx)?,
                _ => spot(kind, args, &text, cx)?,
            };
            let method = match kind {
                "hover" => "textDocument/hover",
                "signature_help" => "textDocument/signatureHelp",
                _ => "textDocument/completion",
            };
            let result = cx.server.request(
                method,
                json!({"textDocument": document, "position": at.position}),
            )?;
            let mut found = match kind {
                "hover" => {
                    let mut out = json!({"kind": kind, "path": path,
                                         "text": markup(&result["contents"])});
                    if result["range"].is_object() {
                        let mut r = line_range(cx, &path, &result["range"]);
                        r.as_object_mut().unwrap().remove("path");
                        out["range"] = r;
                    }
                    out
                }
                "signature_help" => {
                    let signatures: Vec<Value> = result["signatures"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|s| {
                            let label = s["label"].as_str().unwrap_or("");
                            let parameters: Vec<Value> = s["parameters"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|p| match &p["label"] {
                                    Value::Array(o) => {
                                        let a = o[0].as_u64().unwrap_or(0) as usize;
                                        let b = o[1].as_u64().unwrap_or(0) as usize;
                                        let units: Vec<u16> = label.encode_utf16().collect();
                                        json!(String::from_utf16_lossy(
                                            &units[a.min(units.len())..b.min(units.len())]
                                        ))
                                    }
                                    other => other.clone(),
                                })
                                .collect();
                            json!({"label": label, "documentation": markup(&s["documentation"]),
                                   "parameters": parameters})
                        })
                        .collect();
                    json!({"kind": kind, "path": path, "signatures": signatures,
                           "active_signature": result["activeSignature"],
                           "active_parameter": result["activeParameter"]})
                }
                _ => {
                    let items = if result.is_array() {
                        result.as_array().cloned().unwrap_or_default()
                    } else {
                        result["items"].as_array().cloned().unwrap_or_default()
                    };
                    let prefix = identifier_prefix(&text, at.at.0, at.at.1).to_lowercase();
                    let mut rows: Vec<Value> = items
                        .iter()
                        .filter(|item| {
                            let key = item["filterText"]
                                .as_str()
                                .or(item["label"].as_str())
                                .unwrap_or("")
                                .to_lowercase();
                            key.starts_with(&prefix)
                        })
                        .map(|item| {
                            let documentation: String =
                                markup(&item["documentation"]).chars().take(300).collect();
                            json!({"label": item["label"],
                                   "kind": kind_name(&COMPLETION_KINDS, &item["kind"]),
                                   "detail": item["detail"],
                                   "documentation": documentation,
                                   "sort": item["sortText"]})
                        })
                        .collect();
                    rows.sort_by(|a, b| {
                        a["sort"]
                            .as_str()
                            .unwrap_or("")
                            .cmp(b["sort"].as_str().unwrap_or(""))
                            .then_with(|| {
                                a["label"]
                                    .as_str()
                                    .unwrap_or("")
                                    .cmp(b["label"].as_str().unwrap_or(""))
                            })
                    });
                    for row in &mut rows {
                        row.as_object_mut().unwrap().remove("sort");
                    }
                    let total = rows.len();
                    json!({"kind": kind, "path": path, "prefix": prefix, "total": total,
                           "truncated": total > max,
                           "items": rows.into_iter().take(max).collect::<Vec<_>>()})
                }
            };
            if let Some(name) = at.name {
                found["at"] = name;
            }
            Ok(found)
        }
        "inlay_hints" => {
            let (first, last) = line_window(args, &text)?;
            let result = cx.server.request(
                "textDocument/inlayHint",
                json!({"textDocument": document, "range": {
                    "start": {"line": first, "character": 0},
                    "end": {"line": last, "character": 0}}}),
            )?;
            let rows: Vec<Value> = result
                .as_array()
                .into_iter()
                .flatten()
                .map(|hint| {
                    let label = match &hint["label"] {
                        Value::String(s) => s.clone(),
                        Value::Array(parts) => parts
                            .iter()
                            .filter_map(|p| p["value"].as_str())
                            .collect::<String>(),
                        _ => String::new(),
                    };
                    let (line, column) = paths::from_lsp(
                        &text,
                        hint["position"]["line"].as_u64().unwrap_or(0) as u32,
                        hint["position"]["character"].as_u64().unwrap_or(0) as u32,
                    );
                    json!({"line": line, "column": column, "label": label,
                           "kind": match hint["kind"].as_u64() { Some(1) => "type", Some(2) => "parameter", _ => "other" }})
                })
                .collect();
            let total = rows.len();
            Ok(
                json!({"kind": kind, "path": path, "total": total, "truncated": total > max,
                      "items": rows.into_iter().take(max).collect::<Vec<_>>()}),
            )
        }
        "colors" => {
            let result = cx.server.request(
                "textDocument/documentColor",
                json!({"textDocument": document}),
            )?;
            let rows: Vec<Value> = result
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| {
                    let mut row = line_range(cx, &path, &c["range"]);
                    let channel = |k: &str| c["color"][k].as_f64().unwrap_or(0.0);
                    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    row["color"] = json!({"red": channel("red"), "green": channel("green"),
                                          "blue": channel("blue"), "alpha": channel("alpha")});
                    row["hex"] = json!(format!(
                        "#{:02x}{:02x}{:02x}",
                        byte(channel("red")),
                        byte(channel("green")),
                        byte(channel("blue"))
                    ));
                    row
                })
                .collect();
            let total = rows.len();
            Ok(
                json!({"kind": kind, "path": path, "total": total, "truncated": total > max,
                      "items": rows.into_iter().take(max).collect::<Vec<_>>()}),
            )
        }
        _ => {
            let (first, last) = line_window(args, &text)?;
            let legend = &cx.server.capabilities["semanticTokensProvider"]["legend"];
            let types: Vec<&str> = legend["tokenTypes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let modifiers: Vec<&str> = legend["tokenModifiers"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let result = cx.server.request(
                "textDocument/semanticTokens/full",
                json!({"textDocument": document}),
            )?;
            let data: Vec<u32> = result["data"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_u64().map(|v| v as u32))
                .collect();
            let (mut line, mut start) = (0u32, 0u32);
            let mut rows = Vec::new();
            for token in data.as_chunks::<5>().0 {
                if token[0] > 0 {
                    line += token[0];
                    start = token[1];
                } else {
                    start += token[1];
                }
                if line < first || line >= last {
                    continue;
                }
                let (l, c) = paths::from_lsp(&text, line, start);
                let (_, end) = paths::from_lsp(&text, line, start + token[2]);
                let mods: Vec<&str> = modifiers
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| token[4] & (1 << i) != 0)
                    .map(|(_, m)| *m)
                    .collect();
                rows.push(json!({"line": l, "column": c, "length": end - c,
                                 "type": types.get(token[3] as usize).copied().unwrap_or("unknown"),
                                 "modifiers": mods}));
            }
            let total = rows.len();
            Ok(
                json!({"kind": kind, "path": path, "total": total, "truncated": total > max,
                      "items": rows.into_iter().take(max).collect::<Vec<_>>()}),
            )
        }
    }
}

// ---- edit ----

struct TextEdit {
    range: Value,
    new_text: String,
}

fn edit_map(cx: &Cx, edit: &Value) -> Result<BTreeMap<String, Vec<TextEdit>>> {
    let mut out: BTreeMap<String, Vec<TextEdit>> = BTreeMap::new();
    let mut add = |uri: &str, edits: &Value| -> Result<()> {
        let path = paths::instance_path_of(cx.root, uri)
            .filter(|p| cx.docs.open.contains_key(p))
            .ok_or_else(|| {
                anyhow!("unsupported-edit: the edit touches a file outside the place")
            })?;
        let list = out.entry(path).or_default();
        for e in edits.as_array().into_iter().flatten() {
            list.push(TextEdit {
                range: e["range"].clone(),
                new_text: e["newText"].as_str().unwrap_or("").to_string(),
            });
        }
        Ok(())
    };
    if let Some(changes) = edit["changes"].as_object() {
        for (uri, edits) in changes {
            add(uri, edits)?;
        }
    }
    for change in edit["documentChanges"].as_array().into_iter().flatten() {
        if change["kind"].is_string() {
            bail!(
                "unsupported-edit: the server asked to {} a file; edit scripts in Studio instead",
                change["kind"].as_str().unwrap_or("change")
            )
        }
        add(
            change["textDocument"]["uri"].as_str().unwrap_or(""),
            &change["edits"],
        )?;
    }
    Ok(out)
}

fn apply_text_edits(text: &str, edits: &[TextEdit]) -> Result<String> {
    let mut spans = Vec::with_capacity(edits.len());
    for edit in edits {
        let at = |end: &str| -> Result<usize> {
            paths::byte_offset(
                text,
                edit.range[end]["line"].as_u64().unwrap_or(0) as u32,
                edit.range[end]["character"].as_u64().unwrap_or(0) as u32,
            )
        };
        let (start, end) = (at("start")?, at("end")?);
        ensure!(
            start <= end,
            "edit-out-of-range: an edit ends before it starts"
        );
        spans.push((start, end, edit.new_text.as_str()));
    }
    spans.sort_by_key(|s| (s.0, s.1));
    // luau-lsp can return the same edit twice for one reference; apply it once.
    spans.dedup();
    for pair in spans.windows(2) {
        ensure!(pair[0].1 <= pair[1].0, "edit-overlap: two edits overlap");
    }
    let mut out = text.to_string();
    for (start, end, new) in spans.into_iter().rev() {
        out.replace_range(start..end, new);
    }
    Ok(out)
}

fn edit_rows(cx: &Cx, map: &BTreeMap<String, Vec<TextEdit>>) -> Vec<Value> {
    map.iter()
        .map(|(path, edits)| {
            let changes: Vec<Value> = edits
                .iter()
                .map(|e| {
                    let mut row = line_range(cx, path, &e.range);
                    let o = row.as_object_mut().unwrap();
                    o.remove("path");
                    o.remove("excerpt");
                    o.insert("new_text".into(), json!(e.new_text));
                    row
                })
                .collect();
            json!({"path": path, "changes": changes})
        })
        .collect()
}

/// Applies a `WorkspaceEdit` to Studio in one batch, then updates the open documents.
fn apply_edit(cx: &mut Cx, map: &BTreeMap<String, Vec<TextEdit>>) -> Result<Value> {
    let mut batch = Vec::with_capacity(map.len());
    for (path, edits) in map {
        let doc = cx.docs.script(path)?;
        let new_text = apply_text_edits(&doc.text, edits)?;
        batch.push(BatchEntry {
            instance_path: path.clone(),
            expected_digest: Some(cx.docs.stored_digest(path, doc).to_string()),
            new_text,
            create: None,
        });
    }
    if batch.is_empty() {
        return Ok(json!({"status": "empty", "entries": []}));
    }
    let result = (cx.write)(&batch)?;
    let entries: Vec<Value> = result
        .entries
        .iter()
        .map(|e| json!({"path": e.instance_path, "status": e.status}))
        .collect();
    if result.status != BatchStatus::Committed {
        bail!(
            "edit-not-applied: Studio reported {:?}{}; entries: {}",
            result.status,
            result
                .reason
                .as_deref()
                .map(|r| format!(" ({r})"))
                .unwrap_or_default(),
            serde_json::to_string(&entries)?
        )
    }
    for entry in &batch {
        let (server, root) = (cx.server, cx.root);
        cx.docs
            .replace(server, root, &entry.instance_path, &entry.new_text)?;
    }
    Ok(json!({"status": "committed", "entries": entries}))
}

fn edit(args: &Value, cx: &mut Cx) -> Result<Value> {
    let kind = kind_arg(args, &["rename", "code_actions"])?;
    let apply = args["apply"].as_bool().unwrap_or(false);
    let at = target(args, cx)?;
    let document = json!({"uri": at.uri});
    if kind == "rename" {
        let new_name = str_arg(args, "new_name")
            .filter(|n| !n.is_empty())
            .ok_or_else(|| anyhow!("bad-request: rename needs new_name"))?;
        let result = cx.server.request(
            "textDocument/rename",
            json!({"textDocument": document, "position": at.position, "newName": new_name}),
        )?;
        if result.is_null() {
            bail!(
                "not-renamable: nothing renamable at {}:{}:{}",
                at.path,
                usize_arg(args, "line").unwrap_or(0),
                usize_arg(args, "column").unwrap_or(0)
            )
        }
        let map = edit_map(cx, &result)?;
        let mut out =
            json!({"kind": kind, "path": at.path, "edits": edit_rows(cx, &map), "applied": false});
        if apply {
            out["write"] = apply_edit(cx, &map)?;
            out["applied"] = json!(true);
        }
        return Ok(out);
    }
    let text = cx.docs.script(&at.path)?.text.clone();
    let end = match (usize_arg(args, "end_line"), usize_arg(args, "end_column")) {
        (Some(l), Some(c)) => {
            let (l, c) = paths::to_lsp(&text, l, c)?;
            json!({"line": l, "character": c})
        }
        _ => at.position.clone(),
    };
    let range = json!({"start": at.position, "end": end});
    let (first, last) = (
        at.position["line"].as_u64().unwrap_or(0),
        end["line"].as_u64().unwrap_or(0),
    );
    let context: Vec<Value> = pull(cx, &at.path)?
        .into_iter()
        .filter(|d| {
            let s = d["range"]["start"]["line"].as_u64().unwrap_or(0);
            let e = d["range"]["end"]["line"].as_u64().unwrap_or(0);
            s <= last && e >= first
        })
        .collect();
    let result = cx.server.request(
        "textDocument/codeAction",
        json!({"textDocument": document, "range": range,
               "context": {"diagnostics": context, "triggerKind": 1}}),
    )?;
    let actions: Vec<Value> = result.as_array().cloned().unwrap_or_default();
    let rows: Vec<Value> = actions
        .iter()
        .map(|a| {
            json!({"title": a["title"], "kind": a["kind"],
                   "preferred": a["isPreferred"].as_bool().unwrap_or(false),
                   "has_edit": a["edit"].is_object() || a["data"].is_object() || a["data"].is_array(),
                   "command_only": a["command"].is_string() || (a["command"].is_object() && !a["edit"].is_object())})
        })
        .collect();
    let mut out = json!({"kind": kind, "path": at.path, "actions": rows, "applied": false});
    let Some(title) = str_arg(args, "action") else {
        ensure!(
            !apply,
            "bad-request: apply needs action, the exact title of one listed action"
        );
        return Ok(out);
    };
    let mut action = actions
        .iter()
        .find(|a| a["title"].as_str() == Some(title))
        .cloned()
        .ok_or_else(|| {
            anyhow!("not-found: no code action titled {title:?} here; list them without action")
        })?;
    if !action["edit"].is_object() && !action["data"].is_null() {
        action = cx.server.request("codeAction/resolve", action)?;
    }
    ensure!(
        action["edit"].is_object(),
        "unsupported-action: {title:?} runs a command and has no edit"
    );
    let map = edit_map(cx, &action["edit"])?;
    out["edits"] = json!(edit_rows(cx, &map));
    if apply {
        out["write"] = apply_edit(cx, &map)?;
        out["applied"] = json!(true);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_edits_apply_from_the_end_and_refuse_overlap() {
        let text = "local add = 1\nprint(add, add)\n";
        let edit = |l: u32, s: u32, e: u32, t: &str| TextEdit {
            range: json!({"start": {"line": l, "character": s}, "end": {"line": l, "character": e}}),
            new_text: t.into(),
        };
        let out = apply_text_edits(
            text,
            &[
                edit(1, 11, 14, "insert"),
                edit(0, 6, 9, "insert"),
                edit(1, 6, 9, "insert"),
            ],
        )
        .unwrap();
        assert_eq!(out, "local insert = 1\nprint(insert, insert)\n");
        assert!(apply_text_edits(text, &[edit(0, 0, 5, "x"), edit(0, 3, 7, "y")]).is_err());
    }

    #[test]
    fn completion_prefix_stops_at_non_identifier() {
        assert_eq!(identifier_prefix("local x = Inventory.ad", 1, 23), "ad");
        assert_eq!(identifier_prefix("pri", 1, 4), "pri");
        assert_eq!(identifier_prefix("x = ", 1, 5), "");
    }
}
