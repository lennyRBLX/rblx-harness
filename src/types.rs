use anyhow::{anyhow, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::Path;

use crate::source::SourceSet;
use crate::studio_link::BatchEntry;
use crate::studio_write::{self, StudioTarget, StudioWrites};

fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regular expression")
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
// Mask in bytes rather than characters: every slice boundary remains a UTF-8 boundary
// while offsets continue to refer to the original source, including non-ASCII text.
fn mask(src: &str) -> String {
    let b = src.as_bytes();
    let mut o = b.to_vec();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let mut end = i;
        let long = |pos: usize| -> Option<(usize, usize)> {
            if b.get(pos) != Some(&b'[') {
                return None;
            }
            let mut n = pos + 1;
            while b.get(n) == Some(&b'=') {
                n += 1;
            }
            if b.get(n) == Some(&b'[') {
                Some((n + 1, n - pos - 1))
            } else {
                None
            }
        };
        let long_at = if b.get(i..i + 2) == Some(b"--") {
            long(i + 2)
        } else {
            long(i)
        };
        if let Some((p, n)) = long_at {
            let close = format!("]{}]", "=".repeat(n));
            end = src[p..]
                .find(&close)
                .map(|x| p + x + close.len())
                .unwrap_or(b.len());
        } else if b.get(i..i + 2) == Some(b"--") {
            end = src[i..].find('\n').map(|x| i + x).unwrap_or(b.len());
        } else if matches!(b[i], b'\'' | b'"' | b'`') {
            let q = b[i];
            end = i + 1;
            while end < b.len() {
                if b[end] == b'\\' {
                    end = (end + 2).min(b.len());
                } else if b[end] == q {
                    end += 1;
                    break;
                } else {
                    end += 1;
                }
            }
        }
        if end > start {
            for x in &mut o[start..end] {
                if *x != b'\n' && *x != b'\r' {
                    *x = b' ';
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    String::from_utf8(o).expect("mask is UTF-8")
}
#[derive(Clone)]
struct Decl {
    name: String,
    exported: bool,
    start: usize,
    end: usize,
    text: String,
}
fn format_decl(text: &str) -> String {
    text.trim()
        .lines()
        .map(|l| {
            let l = l.trim_end();
            let n = l.bytes().take_while(|b| *b == b' ').count();
            format!("{}{}{}", "\t".repeat(n / 4), " ".repeat(n % 4), &l[n..])
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn parse(src: &str) -> Vec<Decl> {
    let m = mask(src);
    let start_re = re(r"(?m)^(export[ \t]+)?type[ \t]+([A-Za-z_][A-Za-z0-9_]*)\b");
    let mut out = Vec::new();
    for cap in start_re.captures_iter(&m) {
        let mt = cap.get(0).unwrap();
        let eq = m[mt.end()..].find('=').map(|x| x + mt.end());
        let end = if let Some(eq) = eq {
            let b = m.as_bytes();
            let mut depths = [0i32; 3];
            let mut seen = false;
            let mut end = b.len();
            let mut i = eq + 1;
            while i < b.len() {
                match b[i] {
                    b'{' => {
                        depths[0] += 1;
                        seen = true
                    }
                    b'(' => {
                        depths[1] += 1;
                        seen = true
                    }
                    b'[' => {
                        depths[2] += 1;
                        seen = true
                    }
                    b'}' => {
                        depths[0] = (depths[0] - 1).max(0);
                        seen = true
                    }
                    b')' => {
                        depths[1] = (depths[1] - 1).max(0);
                        seen = true
                    }
                    b']' => {
                        depths[2] = (depths[2] - 1).max(0);
                        seen = true
                    }
                    b'\n' if depths == [0, 0, 0] => {
                        if !m[eq + 1..i].trim().is_empty() {
                            seen = true;
                        }
                        let next = m[i + 1..]
                            .trim_start_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
                            .lines()
                            .next()
                            .unwrap_or("")
                            .trim();
                        if seen && !["|", "&", ",", "->"].iter().any(|p| next.starts_with(p)) {
                            end = i;
                            break;
                        }
                    }
                    c if !c.is_ascii_whitespace() => seen = true,
                    _ => {}
                }
                i += 1;
            }
            end
        } else {
            m[mt.end()..]
                .find('\n')
                .map(|x| x + mt.end())
                .unwrap_or(m.len())
        };
        let text = format_decl(&src[mt.start()..end]);
        if !text.contains('=') {
            continue;
        }
        out.push(Decl {
            name: cap[2].to_string(),
            exported: cap.get(1).is_some(),
            start: mt.start(),
            end,
            text,
        });
    }
    out
}
#[derive(Debug)]
struct WriteFailure {
    rule: String,
    message: String,
    operation: Option<usize>,
}
impl std::fmt::Display for WriteFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for WriteFailure {}
fn fail(rule: &str, msg: impl Into<String>) -> anyhow::Error {
    WriteFailure {
        rule: rule.into(),
        message: msg.into(),
        operation: None,
    }
    .into()
}
fn identifier(s: &str) -> bool {
    re(r"^[A-Za-z_][A-Za-z0-9_]*$").is_match(s)
}
fn check_target(op: &Value) -> Result<()> {
    if !identifier(s(op, "owner")) {
        return Err(fail("TYPE8", "owner is required and must be an identifier"));
    }
    if !["public", "service", "controller", "data"].contains(&s(op, "scope")) {
        return Err(fail(
            "TYPE8",
            "scope must be public, service, controller, or data",
        ));
    }
    Ok(())
}
fn find_decl(src: Option<&str>, name: &str) -> Result<Option<Decl>> {
    let mut a: Vec<_> = src
        .map(parse)
        .unwrap_or_default()
        .into_iter()
        .filter(|x| x.name == name)
        .collect();
    if a.len() > 1 {
        return Err(fail("TYPE8", format!("{name} is declared more than once")));
    }
    Ok(a.pop())
}
fn validated(op: &Value, public: bool) -> Result<String> {
    let name = s(op, "type_name");
    if !identifier(name) {
        return Err(fail(
            "TYPE8",
            "type_name is required and must be an identifier",
        ));
    }
    let text = op
        .get("declaration")
        .and_then(Value::as_str)
        .ok_or_else(|| fail("TYPE8", "declaration is required"))?;
    let a = parse(text);
    if a.len() != 1 || a[0].name != name || a[0].text.trim() != text.trim() {
        return Err(fail(
            "TYPE8",
            format!("declaration must contain exactly {name}"),
        ));
    }
    if public && !a[0].exported {
        return Err(fail(
            "TYPE8",
            format!("{name} must be exported in the feature Types module"),
        ));
    }
    if !public && a[0].exported {
        return Err(fail(
            "TYPE8",
            format!("{name} is private and uses a local type declaration"),
        ));
    }
    Ok(a[0].text.clone())
}
fn insert(src: Option<&str>, decl: &str, public: bool) -> String {
    let Some(src) = src else {
        return format!("{decl}{}", if public { "\n\nreturn {}\n" } else { "\n" });
    };
    let p = re(r"(?m)^[ \t]*return\b")
        .find_iter(src)
        .last()
        .map(|x| x.start())
        .unwrap_or(src.len());
    let before = src[..p].trim_end();
    let after = src[p..].trim_start_matches(['\r', '\n']);
    format!(
        "{before}{}{decl}{}",
        if before.is_empty() { "" } else { "\n\n" },
        if after.is_empty() {
            String::from("\n")
        } else {
            format!("\n\n{after}")
        }
    )
}
fn delete(src: &str, d: &Decl) -> String {
    let before = src[..d.start].trim_end();
    let after = src[d.end..].trim_start_matches(['\r', '\n']);
    format!(
        "{before}{}{after}",
        if !before.is_empty() && !after.is_empty() {
            "\n\n"
        } else {
            ""
        }
    )
}
type Overlay<K> = BTreeMap<K, Option<String>>;
/// Resolves `(operation, create, move_source, overlay)` to a target; a move source ignores
/// `--parent`.
type Destination<'a, K> = dyn Fn(&Value, bool, bool, &Overlay<K>) -> Result<K> + 'a;
/// One type operation against an overlay keyed by file path or instance path. `dest` resolves
/// an operation's target; `read` returns a target's current text.
fn apply_type_with<K: Ord + Clone>(
    op: &Value,
    overlay: &mut Overlay<K>,
    dest: &Destination<'_, K>,
    read: &dyn Fn(&K, &Overlay<K>) -> Option<String>,
) -> Result<(String, Option<String>, K, Option<K>)> {
    let action = s(op, "action");
    let name = s(op, "type_name");
    if !["create", "update", "move", "delete"].contains(&action) {
        return Err(fail(
            "TYPE8",
            "action must be create, update, move, or delete",
        ));
    }
    if name.is_empty() {
        return Err(fail("TYPE8", "type_name is required"));
    }
    let public = s(op, "scope") == "public";
    if action == "move" {
        let from = op
            .get("from")
            .filter(|x| x.is_object())
            .ok_or_else(|| fail("TYPE8", "move requires from"))?;
        let source = dest(from, false, true, overlay)?;
        let text = read(&source, overlay);
        let d = find_decl(text.as_deref(), name)?
            .ok_or_else(|| fail("TYPE8", format!("{name} does not exist at the move source")))?;
        let target = dest(op, true, false, overlay)?;
        let other = read(&target, overlay);
        if find_decl(other.as_deref(), name)?.is_some() {
            return Err(fail(
                "TYPE8",
                format!("{name} already exists at the move destination"),
            ));
        }
        let mut copy = op.clone();
        if s(op, "declaration").is_empty() {
            copy["declaration"] = json!(d.text);
        }
        let decl = validated(&copy, public)?;
        overlay.insert(source.clone(), Some(delete(text.as_deref().unwrap(), &d)));
        overlay.insert(
            target.clone(),
            Some(insert(other.as_deref(), &decl, public)),
        );
        return Ok(("moved".into(), Some(decl), target, Some(source)));
    }
    let path = dest(op, action == "create", false, overlay)?;
    let text = read(&path, overlay);
    let old = find_decl(text.as_deref(), name)?;
    if action == "delete" {
        let d = old.ok_or_else(|| fail("TYPE8", format!("{name} does not exist")))?;
        overlay.insert(path.clone(), Some(delete(text.as_deref().unwrap(), &d)));
        return Ok(("deleted".into(), None, path, None));
    }
    let decl = validated(op, public)?;
    if action == "create" {
        if old.is_some() {
            return Err(fail("TYPE8", format!("{name} already exists")));
        }
        overlay.insert(path.clone(), Some(insert(text.as_deref(), &decl, public)));
        return Ok(("created".into(), Some(decl), path, None));
    }
    let d = old.ok_or_else(|| fail("TYPE8", format!("{name} does not exist")))?;
    if d.text == decl {
        return Ok(("unchanged".into(), Some(decl), path, None));
    }
    let text = text.unwrap();
    overlay.insert(
        path.clone(),
        Some(format!("{}{}{}", &text[..d.start], decl, &text[d.end..])),
    );
    Ok(("updated".into(), Some(decl), path, None))
}

/// Instance path of a type operation's target in the Studio layout. `--parent` is an escaped
/// instance path under one of the writer roots.
fn studio_destination(
    set: &SourceSet,
    op: &Value,
    create: bool,
    parent: Option<&str>,
    overlay: &Overlay<String>,
) -> Result<String> {
    check_target(op)?;
    let owner = s(op, "owner");
    let scope = s(op, "scope");
    let module = s(op, "module").replace('\\', "/");
    let module = module.trim_matches('/');
    let bad_module = !module.is_empty()
        && module
            .split('/')
            .any(|x| x.is_empty() || x == "." || x == "..");
    let exists = |path: &str| -> Result<bool> {
        if overlay.get(path).is_some_and(Option::is_some) {
            return Ok(true);
        }
        match set
            .entries
            .iter()
            .filter(|e| e.instance_path == path)
            .count()
        {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(fail("TYPE8", format!("several scripts share {path}"))),
        }
    };
    let join = |base: &str, rel: &str| {
        rel.split('/')
            .fold(base.to_string(), |acc, seg| studio_write::child(&acc, seg))
    };
    if let Some(parent) = parent {
        if scope == "data" {
            return Err(fail("TYPE8", "parent cannot override generated owner data"));
        }
        if bad_module {
            return Err(fail("TYPE8", "module must stay inside parent"));
        }
        return Ok(join(parent, if module.is_empty() { owner } else { module }));
    }
    let place = s(op, "place");
    match scope {
        "data" => Err(fail(
            "TYPE8",
            "scope must be public, service, controller, or data",
        )),
        "public" if !place.is_empty() => Err(fail(
            "TYPE8",
            "public types live in the shared ReplicatedStorage/Types in Studio; omit place",
        )),
        "public" => Ok(studio_write::child(studio_write::TYPES, owner)),
        _ => {
            let base = match (scope, place.is_empty()) {
                ("service", true) => studio_write::SERVICES,
                ("service", false) => studio_write::PLACE_SERVICES,
                (_, true) => studio_write::CONTROLLERS,
                (_, false) => studio_write::PLACE_CONTROLLERS,
            };
            let owner_path = studio_write::child(base, owner);
            if !exists(&owner_path)? {
                return Err(fail("TYPE8", format!("{scope} {owner} does not exist")));
            }
            if module.is_empty() {
                return Ok(owner_path);
            }
            if bad_module {
                return Err(fail("TYPE8", "module must stay inside its owner"));
            }
            let target = join(&owner_path, module);
            if exists(&target)? || create {
                Ok(target)
            } else {
                Err(fail(
                    "TYPE8",
                    format!("{owner}/{module} module does not exist"),
                ))
            }
        }
    }
}

fn number_failure(e: anyhow::Error, number: usize) -> anyhow::Error {
    match e.downcast::<WriteFailure>() {
        Ok(mut e) => {
            e.operation = Some(number);
            e.into()
        }
        Err(e) => e,
    }
}

/// Plans a `types write` against Studio scripts read into `set`: type operations edit texts in
/// memory, data operations run the data checkers over loopback, and the result is one batch.
/// Nothing is written to disk, and no declaration cache is kept.
pub fn plan_types_studio(
    set: &SourceSet,
    ops: &[Value],
    parent: Option<&str>,
) -> Result<(Vec<Value>, Vec<BatchEntry>)> {
    if ops.is_empty() || ops.iter().any(|o| !o.is_object()) {
        return Err(fail(
            "TYPE8",
            "operations must be a non-empty list of objects",
        ));
    }
    if let Some(p) = parent {
        let valid = !p.trim().is_empty()
            && p.split('/').all(|x| !x.is_empty() && x != "." && x != "..")
            && studio_write::WRITE_ROOTS.contains(&p.split('/').next().unwrap_or_default())
            && p.contains('/');
        if !valid {
            return Err(fail(
                "TYPE8",
                "parent must be an instance path below ReplicatedStorage, ServerScriptService or StarterPlayer",
            ));
        }
    }
    let mut overlay: Overlay<String> = BTreeMap::new();
    let mut outcomes = Vec::new();
    let mut data = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if s(op, "scope") == "data" {
            if parent.is_some() {
                return Err(WriteFailure {
                    rule: "TYPE8".into(),
                    message: "parent cannot override generated owner data".into(),
                    operation: Some(i + 1),
                }
                .into());
            }
            data.push((i + 1, op));
            continue;
        }
        let (status, decl, path, source) = apply_type_with(
            op,
            &mut overlay,
            &|op, create, move_source, overlay| {
                let parent = if move_source { None } else { parent };
                studio_destination(set, op, create, parent, overlay)
            },
            &|path, overlay| {
                overlay
                    .get(path)
                    .cloned()
                    .unwrap_or_else(|| set.get(path).map(|e| e.text.to_string()))
            },
        )
        .map_err(|e| number_failure(e, i + 1))?;
        let name = s(op, "type_name");
        let module = s(op, "module").trim_matches('/');
        let qualified = if s(op, "scope") == "public" || module.is_empty() {
            format!("{}.{name}", s(op, "owner"))
        } else {
            format!("{}/{module}.{name}", s(op, "owner"))
        };
        outcomes.push(json!({"number":i+1,"outcome":status,"name":qualified,"declaration":decl,"path":path,"source":source,"show_declaration":true,"type_name":name}));
    }
    let mut writes = StudioWrites::new(set);
    for (path, text) in &overlay {
        if let Some(text) = text {
            writes.put(path, text.clone(), "ModuleScript")?;
        }
    }
    for out in &outcomes {
        if out["declaration"].is_null() {
            continue;
        }
        let text = writes.read(s(out, "path"))?;
        let found = find_decl(text.as_deref(), s(out, "type_name"))?;
        if found.is_none_or(|d| Some(d.text.as_str()) != out["declaration"].as_str()) {
            return Err(fail(
                "TYPE1",
                format!("{} is not a complete Luau declaration", s(out, "name")),
            ));
        }
    }
    for (number, op) in data {
        outcomes.push(studio_data_op(&mut writes, number, op)?);
    }
    outcomes.sort_by_key(|x| x["number"].as_u64());
    Ok((outcomes, writes.batch()?))
}

fn studio_data_op(writes: &mut StudioWrites<'_>, number: usize, op: &Value) -> Result<Value> {
    let owner = s(op, "owner");
    let field = s(op, "field_path");
    if owner.is_empty() || field.is_empty() {
        return Err(WriteFailure {
            rule: "DATA37".into(),
            message: "data operation requires owner and field_path".into(),
            operation: Some(number),
        }
        .into());
    }
    let action = s(op, "action");
    if !["create", "update", "delete"].contains(&action) {
        return Err(fail(
            "TYPE8",
            "data action must be create, update, or delete",
        ));
    }
    let (default, dev) = if action == "delete" {
        ("nil", "nil")
    } else {
        (s(op, "default_value"), s(op, "development_value"))
    };
    if default.is_empty() || dev.is_empty() {
        return Err(fail(
            "TYPE8",
            "data operation requires Default and Development values",
        ));
    }
    let key = format!("{}.{}", owner, field.trim_matches('.'));
    let applied = match studio_write::stage_data_edit(writes, &key, default, dev)? {
        Ok(applied) => applied,
        Err(refusal) => {
            let (rule, message) = if refusal.stage == "core" {
                let rule = re(r"(?:^|\|)(GATE[1-7]|TYPE\d+|DATA\d+)!?\|")
                    .captures(&refusal.detail)
                    .map(|c| c[1].to_string());
                let message: String = refusal
                    .detail
                    .lines()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(240)
                    .collect();
                (rule, message)
            } else {
                let rule = re(r"\[(GATE[1-7]|DATA\d+|TYPE\d+)\]")
                    .captures(&refusal.detail)
                    .map(|c| c[1].to_string());
                (
                    rule,
                    refusal.detail.lines().skip(1).collect::<Vec<_>>().join(" "),
                )
            };
            return Err(WriteFailure {
                rule: rule.unwrap_or_else(|| "GATE4".into()),
                message,
                operation: Some(number),
            }
            .into());
        }
    };
    let prior = find_decl(applied.prior_default.as_deref(), owner)?;
    let after = find_decl(Some(&applied.default), owner)?;
    let unchanged = match (&prior, &after) {
        (None, None) => true,
        (Some(a), Some(b)) => a.text == b.text,
        _ => false,
    };
    if action == "delete" && unchanged {
        return Err(fail("TYPE8", format!("{key} does not exist")));
    }
    let status = if action == "delete" {
        "deleted"
    } else if prior.is_none() {
        "created"
    } else if unchanged {
        "unchanged"
    } else {
        "updated"
    };
    Ok(
        json!({"number":number,"outcome":status,"name":format!("PlayerData.{owner}"),"declaration":after.map(|d| d.text),"path":studio_write::child(studio_write::PLAYER_DATA, "Default"),"source":null,"show_declaration":action!="delete","type_name":owner}),
    )
}

/// Reads the target place, plans the operations and commits them in one batch.
fn write_types_studio(
    target: &StudioTarget,
    ops: &[Value],
    parent: Option<&str>,
) -> Result<Vec<Value>> {
    let mut rpc = target.connect()?;
    let set = studio_write::read_write_roots(&mut rpc)?;
    let (outcomes, batch) = plan_types_studio(&set, ops, parent)?;
    studio_write::commit(&mut rpc, &batch)?;
    let root = std::env::current_dir()?;
    if let Err(failure) = studio_type_errors(&root, &mut rpc, target, &set, &batch) {
        return Err(failure);
    }
    Ok(outcomes)
}

/// The place name AGENTS.md maps to the PlaceId open in `target`, if any.
fn mapped_place(root: &Path, rpc: &mut crate::studio_link::StudioRpc, target: &StudioTarget) -> Option<String> {
    let places = crate::studio::read_places_block(&root.join("AGENTS.md")).ok()?;
    if places.is_empty() {
        return None;
    }
    let id = rpc.read_place_identity(&target.studio_id).ok()?["place_id"].as_u64()?;
    places.into_iter().find(|(_, p)| *p == id).map(|(name, _)| name)
}

/// TYPE1 for Studio writes: asks the place's language server for errors in the written
/// scripts. On an error, restores every updated script in one more batch and fails; created
/// scripts stay for Studio's undo. A place that AGENTS.md does not map, or whose server cannot
/// answer, skips the check.
fn studio_type_errors(
    root: &Path,
    rpc: &mut crate::studio_link::StudioRpc,
    target: &StudioTarget,
    set: &crate::source::SourceSet,
    batch: &[BatchEntry],
) -> Result<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let Some(place) = mapped_place(root, rpc, target) else {
        return Ok(());
    };
    let paths: Vec<&str> = batch.iter().map(|e| e.instance_path.as_str()).collect();
    let args = json!({"place": place, "paths": paths, "limit": 20});
    let Ok(report) = crate::lsp::query(root, "diagnostics", args) else {
        return Ok(());
    };
    let first = report["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["severity"] == "error");
    let Some(first) = first else {
        return Ok(());
    };
    let line = format!(
        "{}({},{}): {}",
        first["path"].as_str().unwrap_or(""),
        first["line"],
        first["column"],
        first["message"].as_str().unwrap_or("")
    );
    let restore: Vec<BatchEntry> = batch
        .iter()
        .filter(|e| e.create.is_none())
        .filter_map(|e| {
            let original = set.get(&e.instance_path)?;
            Some(BatchEntry {
                instance_path: e.instance_path.clone(),
                expected_digest: Some(crate::source_digest::digest(e.new_text.as_bytes())),
                new_text: original.text.to_string(),
                create: None,
            })
        })
        .collect();
    let restored = studio_write::commit(rpc, &restore).map(|_| "restored updated scripts");
    let created = batch.iter().filter(|e| e.create.is_some()).count();
    Err(fail(
        "TYPE1",
        format!(
            "{}; {}{}",
            line.chars().take(240).collect::<String>(),
            restored.unwrap_or("could not restore updated scripts; use Studio undo"),
            if created > 0 {
                format!("; {created} created script(s) remain until Studio undo")
            } else {
                String::new()
            }
        ),
    ))
}

pub fn run(args: &[OsString]) -> Result<i32> {
    let strings: Vec<String> = args
        .iter()
        .map(|x| x.to_string_lossy().into_owned())
        .collect();
    let action = strings.first().map(String::as_str).unwrap_or("");
    let mut parent = None;
    let mut request = None;
    let mut request_file = None;
    let mut operations = Vec::new();
    let mut studio_id: Option<String> = None;
    let mut mcp_cmd: Option<String> = None;
    let mut i = 1;
    while i < strings.len() {
        let token = &strings[i];
        let (key, inline) = token
            .split_once('=')
            .map(|(a, b)| (a, Some(b.to_string())))
            .unwrap_or((token.as_str(), None));
        let needs = matches!(
            key,
            "--root"
                | "--parent"
                | "--session"
                | "--request"
                | "--request-file"
                | "--operation"
                | "--studio-id"
                | "--mcp-cmd"
        );
        let value = if needs {
            if let Some(x) = inline {
                Some(x)
            } else {
                i += 1;
                Some(
                    strings
                        .get(i)
                        .cloned()
                        .ok_or_else(|| anyhow!("{key} requires a value"))?,
                )
            }
        } else {
            None
        };
        match key {
            // The project is the process root; `--root` before the family sets it.
            "--root" => {}
            "--parent" => parent = value,
            "--studio-id" => studio_id = value,
            "--mcp-cmd" => mcp_cmd = value,
            "--session" | "--gate" => {}
            "--request" => request = value,
            "--request-file" => request_file = value,
            "--operation" => operations.push(value.unwrap()),
            _ => return Err(anyhow!("unrecognized argument: {token}")),
        }
        i += 1;
    }
    match action {
        "write" => {
            let parse_request = || -> Result<Value> {
                if let Some(path) = request_file {
                    Ok(serde_json::from_slice(&fs::read(path)?)?)
                } else if let Some(text) = request {
                    if text == "-" {
                        let mut s = String::new();
                        std::io::stdin().read_to_string(&mut s)?;
                        Ok(serde_json::from_str(&s)?)
                    } else {
                        Ok(serde_json::from_str(&text)?)
                    }
                } else {
                    Ok(Value::Array(
                        operations
                            .iter()
                            .map(|x| serde_json::from_str(x))
                            .collect::<std::result::Result<Vec<_>, _>>()?,
                    ))
                }
            };
            let value = match parse_request() {
                Ok(v) => v,
                Err(e) => {
                    println!("BLOCKED|TYPE8|invalid JSON request: {e}");
                    return Ok(2);
                }
            };
            let value = value.get("operations").cloned().unwrap_or(value);
            let ops = match value.as_array() {
                Some(x) if !x.is_empty() => x,
                _ => {
                    println!("BLOCKED|TYPE8|at least one operation is required");
                    return Ok(2);
                }
            };
            let Some(id) = &studio_id else {
                println!("BLOCKED|TYPE8|types write edits Studio scripts; pass --studio-id <id>");
                return Ok(2);
            };
            let written = write_types_studio(
                &StudioTarget {
                    studio_id: id.clone(),
                    mcp_cmd: mcp_cmd.clone(),
                },
                ops,
                parent.as_deref(),
            );
            match written {
                Ok(out) => {
                    if out.len() == 1 {
                        let x = &out[0];
                        println!(
                            "OK|{}{}",
                            s(x, "outcome"),
                            if s(x, "outcome") == "deleted" {
                                format!("|{}", s(x, "name"))
                            } else {
                                String::new()
                            }
                        );
                        if !x["declaration"].is_null()
                            && x["show_declaration"].as_bool().unwrap_or(true)
                        {
                            println!("{}", s(x, "declaration"));
                        }
                    } else {
                        println!("OK");
                        for (i, x) in out.iter().enumerate() {
                            if i > 0 {
                                println!();
                            }
                            println!("{}|{}|{}", x["number"], s(x, "outcome"), s(x, "name"));
                            if !x["declaration"].is_null()
                                && x["show_declaration"].as_bool().unwrap_or(true)
                            {
                                println!("{}", s(x, "declaration"));
                            }
                        }
                    }
                    Ok(0)
                }
                Err(e) => {
                    if let Some(w) = e.downcast_ref::<WriteFailure>() {
                        println!(
                            "BLOCKED|{}{}|{}",
                            w.rule,
                            w.operation
                                .map(|n| format!("|operation {n}"))
                                .unwrap_or_default(),
                            w.message
                        );
                        Ok(2)
                    } else {
                        println!("ENV|{e}");
                        Ok(3)
                    }
                }
            }
        }
        _ => Err(anyhow!("unknown types action: {action}")),
    }
}
