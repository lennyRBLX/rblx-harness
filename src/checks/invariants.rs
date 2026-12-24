//! `check studio --invariants`: a read-only probe of the place's expected condition: run mode,
//! named instances, property values and names that must be gone. It reads no scripts.
use super::studio::read_stdin;
use crate::{
    lsp::paths,
    studio_write::{escape_segment, StudioTarget},
};
use anyhow::{anyhow, ensure, Context, Result};
use serde_json::{json, Value};
use std::{io::Read, path::Path};

const PROBE_LUAU: &str = include_str!("invariants.luau");
const FILE_LIMIT: u64 = 1024 * 1024;

/// The invariants `source` holds: a JSON object as written, `-` for stdin, or a file in `root`.
pub(super) fn spec(root: &Path, source: &str) -> Result<Value> {
    let text = if source == "-" {
        read_stdin()?
    } else if source.trim_start().starts_with('{') {
        source.to_string()
    } else {
        let mut text = String::new();
        crate::open_project_file(root, source, FILE_LIMIT)
            .and_then(|(_, mut file)| Ok(file.read_to_string(&mut text)?))
            .with_context(|| {
                format!(
                    "--invariants takes a JSON object, `-` or a project file; {source:?} is none"
                )
            })?;
        text
    };
    let spec: Value = serde_json::from_str(&text).context("--invariants takes a JSON object")?;
    ensure!(spec.is_object(), "--invariants takes a JSON object");
    Ok(spec)
}

/// The escaped `/`-joined form of an instance path as a caller wrote it.
fn exact(text: &str) -> Result<String> {
    Ok(paths::container_names(text)?
        .iter()
        .map(|n| escape_segment(n))
        .collect::<Vec<_>>()
        .join("/"))
}

/// Whether Studio holds the expected value. Numbers with a fraction compare at 32-bit
/// precision, which most number properties hold.
fn same(found: &Value, expect: &Value) -> bool {
    match (found.as_f64(), expect.as_f64()) {
        (Some(found), Some(expect)) => {
            let fraction = found.fract() != 0.0 || expect.fract() != 0.0;
            found == expect || fraction && found as f32 == expect as f32
        }
        _ => found == expect,
    }
}

/// The rows `spec` asks for, each with the check its probe runs.
fn plan(spec: &Value) -> Result<Vec<(Value, Value)>> {
    let mut plan = Vec::new();
    for (path, expect) in spec["enabled"].as_object().into_iter().flatten() {
        let expect = expect
            .as_bool()
            .ok_or_else(|| anyhow!("invariants: enabled.{path} must be true or false"))?;
        plan.push((
            json!({"kind": "enabled", "path": path, "expect": expect}),
            json!({"kind": "enabled", "path": exact(path)?}),
        ));
    }
    for item in spec["counts"].as_array().into_iter().flatten() {
        let path = item["path"]
            .as_str()
            .ok_or_else(|| anyhow!("invariants: each count needs a path"))?;
        ensure!(
            ["equals", "min", "max"].iter().any(|k| item[*k].is_u64()),
            "invariants: count {path} needs equals, min or max"
        );
        let mut row = json!({"kind": "count", "path": path});
        for key in ["class", "equals", "min", "max"] {
            if !item[key].is_null() {
                row[key] = item[key].clone();
            }
        }
        plan.push((
            row,
            json!({"kind": "count", "path": exact(path)?, "class": item["class"]}),
        ));
    }
    for path in spec["absent"].as_array().into_iter().flatten() {
        let path = path
            .as_str()
            .ok_or_else(|| anyhow!("invariants: absent holds instance paths"))?;
        plan.push((
            json!({"kind": "absent", "path": path}),
            json!({"kind": "absent", "path": exact(path)?}),
        ));
    }
    if let Some(targets) = spec.get("properties") {
        let shape = "invariants: properties maps each path to an object of expected values";
        for (path, values) in targets.as_object().context(shape)? {
            for (property, expect) in values.as_object().context(shape)? {
                plan.push((
                    json!({"kind": "property", "path": path, "property": property,
                           "expect": expect}),
                    json!({"kind": "property", "path": exact(path)?, "property": property}),
                ));
            }
        }
    }
    if let Some(names) = spec.get("absent_names") {
        let shape = "invariants: absent_names holds names or {\"name\", \"under\"} objects";
        for item in names.as_array().context(shape)? {
            let name = item.as_str().or(item["name"].as_str()).context(shape)?;
            let mut row = json!({"kind": "absent_name", "name": name});
            let mut check = row.clone();
            if !item["under"].is_null() {
                let under = item["under"].as_str().context(shape)?;
                row["under"] = json!(under);
                check["path"] = json!(exact(under)?);
            }
            plan.push((row, check));
        }
    }
    Ok(plan)
}

/// Fills a planned `row` with what the probe found and whether it passes.
fn judge(row: &mut Value, answer: &Value) {
    let present = answer["found"] == "present";
    let value = &answer["value"];
    let pass = match row["kind"].as_str() {
        Some("enabled") => {
            row["found"] = value.clone();
            present && *value == row["expect"]
        }
        Some("property") => {
            row["found"] = value.clone();
            if answer["error"].is_string() {
                row["error"] = answer["error"].clone();
            }
            present && answer["error"].is_null() && same(value, &row["expect"])
        }
        Some("count") => {
            let count = value.as_u64();
            row["found"] = json!(count);
            count.is_some_and(|n| {
                row["equals"].as_u64().is_none_or(|e| n == e)
                    && row["min"].as_u64().is_none_or(|m| n >= m)
                    && row["max"].as_u64().is_none_or(|m| n <= m)
            })
        }
        Some("absent_name") => {
            row["found"] = value.clone();
            if *value != 0 {
                row["at"] = answer["at"].clone();
            }
            present && *value == 0
        }
        _ => {
            row["found"] = answer["found"].clone();
            answer["found"] == "missing"
        }
    };
    if !present && row["kind"] != "absent" {
        row["found"] = answer["found"].clone();
    }
    row["pass"] = json!(pass);
}

/// Checks `spec` in the target Studio. Every key is optional: `mode`, `enabled` {path: bool},
/// `counts` [{path, class, equals | min | max}], `absent` [path], `properties` {path: {name:
/// value}} and `absent_names` [name | {name, under}]. Returns one row per invariant with `pass`.
pub(super) fn check(target: &StudioTarget, spec: &Value) -> Result<Value> {
    let plan = plan(spec)?;
    let mut rows: Vec<Value> = Vec::new();
    let mut rpc = target.connect()?;
    if let Some(mode) = spec["mode"].as_str() {
        let studios = rpc.list_studios()?;
        let found = studios
            .iter()
            .find(|s| s["id"] == target.studio_id.as_str())
            .map(|s| s["mode"].as_str().unwrap_or("Edit").to_string());
        let pass = found.as_ref().is_some_and(|f| f.eq_ignore_ascii_case(mode));
        rows.push(json!({"kind": "mode", "expect": mode, "found": found, "pass": pass}));
    }
    if !plan.is_empty() {
        let checks: Vec<&Value> = plan.iter().map(|(_, check)| check).collect();
        let code = crate::studio_link::luau_request(PROBE_LUAU, &json!({"checks": checks}));
        let raw = rpc.call(
            "execute_luau",
            json!({"code": code, "datamodel_type": "Edit"}),
            Some(&target.studio_id),
        )?;
        let reply = crate::studio_link::decode_reply(&raw)?;
        let answers = reply["rows"].as_array().cloned().unwrap_or_default();
        ensure!(
            answers.len() == plan.len(),
            "invariants: the probe returned {} rows for {} checks",
            answers.len(),
            plan.len()
        );
        for ((mut row, _), answer) in plan.into_iter().zip(&answers) {
            judge(&mut row, answer);
            rows.push(row);
        }
    }
    ensure!(
        !rows.is_empty(),
        "invariants: name at least one of mode, enabled, counts, absent, properties or absent_names"
    );
    let failed = rows.iter().filter(|r| r["pass"] != true).count();
    Ok(json!({
        "status": if failed == 0 { "pass" } else { "fail" },
        "failed": failed,
        "invariants": rows,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_compare_at_the_precision_a_property_holds() {
        assert!(same(&json!(f64::from(0.3_f32)), &json!(0.3)));
        assert!(same(&json!(0), &json!(0.0)));
        assert!(!same(&json!(16_777_217), &json!(16_777_216)));
        assert!(!same(&json!("0"), &json!(0)));
        assert!(same(&Value::Null, &Value::Null));
    }
}
