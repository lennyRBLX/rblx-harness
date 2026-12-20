//! `studio backup`, `studio checkpoint`, `studio models` and `studio attributes`: labelled
//! in-place copies under `ServerStorage/HarnessBackups`, restores and comparisons against them,
//! script-free `.rbxm` models carried in and out, and attribute audits and removals. Script
//! text is read into memory only; model files hold no scripts.
use crate::source::{Scope, SourceCache, SourceSet};
use crate::studio_link::{decode_reply, luau_request, BatchEntry, Create, RemoveAttributes, StudioRpc};
use crate::studio_session::instance_path;
use crate::studio_write::{commit, parent_of, StudioTarget};
use anyhow::{anyhow, bail, ensure, Result};
use base64::Engine;
use clap::Parser;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
};

const TREE_LUAU: &str = include_str!("studio_link/tree.luau");
/// Where backups live; each label folder carries `HarnessBackup=true`.
pub const BACKUP_ROOT: &str = "ServerStorage/HarnessBackups";
/// Model bytes per page: a multiple of 3 whose base64 stays under the 100,000-character return.
const PAGE_BYTES: usize = 72_000;
const MODEL_LIMIT: u64 = 64 * 1024 * 1024;
const SCRIPT_CLASSES: [&str; 3] = ["Script", "LocalScript", "ModuleScript"];

fn print(value: Value) {
    println!("{value}");
}

fn refuse(status: &str, detail: Value) -> i32 {
    let mut out = json!({"status": status});
    if let Value::Object(extra) = detail {
        out.as_object_mut().unwrap().extend(extra);
    }
    print(out);
    2
}

fn environment(result: Result<i32>) -> Result<i32> {
    match result {
        Ok(code) => Ok(code),
        Err(e) => {
            let text = format!("{e:#}");
            let cause = text.split_once(": ").map_or("", |(c, _)| c);
            if cause.starts_with("studiomcp") || cause == "unknown-studio" {
                print(json!({"status": "unavailable", "cause": cause, "detail": text}));
                return Ok(3);
            }
            if ["local-place", "unsaved-place", "studio-write-refused"].contains(&cause) {
                return Ok(refuse("refused", json!({"cause": cause, "detail": text})));
            }
            Err(e)
        }
    }
}

fn target(studio_id: &str, mcp_cmd: Option<String>) -> StudioTarget {
    StudioTarget {
        studio_id: studio_id.to_string(),
        mcp_cmd,
    }
}

fn tree(rpc: &mut StudioRpc, request: Value) -> Result<Value> {
    let code = luau_request(TREE_LUAU, &request);
    let text = rpc.call(
        "execute_luau",
        json!({"code": code, "datamodel_type": "Edit"}),
        None,
    )?;
    decode_reply(&text)
}

fn valid_label(label: &str) -> Result<()> {
    ensure!(
        !label.is_empty()
            && label.len() <= 64
            && label.as_bytes()[0].is_ascii_alphanumeric()
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        "--label takes 1-64 ASCII letters, digits, '-', '_' or '.', starting with a letter or digit"
    );
    Ok(())
}

fn label_path(label: &str) -> String {
    format!("{BACKUP_ROOT}/{label}")
}

// ---------------------------------------------------------------------------------------------
// Backups and checkpoints

/// Clones `paths` into `ServerStorage/HarnessBackups/<label>` in one Edit call.
fn save_backup(rpc: &mut StudioRpc, studio_id: &str, label: &str, paths: &[String]) -> Result<i32> {
    valid_label(label)?;
    ensure!(!paths.is_empty(), "name at least one instance path");
    let paths: Vec<String> = paths.iter().map(|p| instance_path(p)).collect::<Result<_>>()?;
    rpc.ensure_writable(Some(studio_id))?;
    let created = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let reply = tree(
        rpc,
        json!({"op": "backup", "label": label, "paths": paths, "created": created}),
    )?;
    if reply["status"] != "saved" {
        return Ok(refuse("refused", json!({"cause": reply["reason"], "path": reply["path"],
            "detail": reply["detail"]})));
    }
    print(json!({"status": "saved", "label": label, "path": reply["path"], "copies": reply["copies"]}));
    Ok(0)
}

#[derive(Parser)]
#[command(name = "studio backup")]
struct BackupArgs {
    /// Escaped `/`-joined instance paths or JSON arrays of names.
    #[arg(required = true)]
    paths: Vec<String>,
    #[arg(long)]
    label: String,
    #[arg(long)]
    studio_id: String,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

fn backup(a: BackupArgs) -> Result<i32> {
    let mut rpc = target(&a.studio_id, a.mcp_cmd).connect()?;
    save_backup(&mut rpc, &a.studio_id, &a.label, &a.paths)
}

#[derive(Parser)]
#[command(name = "studio checkpoint")]
struct CheckpointArgs {
    /// `save`, `restore` or `compare`.
    action: String,
    #[arg(long)]
    label: String,
    /// Instances to copy; `save` only.
    #[arg(long)]
    path: Vec<String>,
    #[arg(long)]
    studio_id: String,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

/// One copied script matched to its live path.
struct Pair {
    live: String,
    copy: Option<(String, String, String)>,
}

/// Matches each script in a checkpoint to its live path, plus live scripts added since.
fn checkpoint_pairs(rpc: &mut StudioRpc, label: &str) -> Result<std::result::Result<(Vec<Pair>, SourceSet), Value>> {
    let listing = tree(rpc, json!({"op": "backups", "label": label}))?;
    if listing["status"] != "present" {
        return Ok(Err(json!({"cause": "checkpoint-missing", "label": label, "detail": listing["status"]})));
    }
    let copies = listing["copies"].as_array().cloned().unwrap_or_default();
    let mut mapping = Vec::new();
    for copy in &copies {
        let (Some(copy_path), Some(source)) = (copy["path"].as_str(), copy["source"].as_str()) else {
            continue;
        };
        mapping.push((copy_path.to_string(), source.to_string()));
    }
    ensure!(!mapping.is_empty(), "checkpoint-empty: {label} holds no copies with HarnessSource");
    let probe = rpc.probe_instances(&mapping.iter().map(|(_, s)| s.clone()).collect::<Vec<_>>())?;
    let mut roots = vec![label_path(label)];
    for entry in &probe.entries {
        if entry.present() {
            roots.push(entry.instance_path.clone());
        } else if entry.status == "ambiguous" {
            return Ok(Err(json!({"cause": "ambiguous", "path": entry.instance_path})));
        }
    }
    let set = rpc.read_sources(&Scope::Roots(roots), &mut SourceCache::new())?;
    let ambiguous: BTreeSet<&str> = set.ambiguous().into_iter().collect();
    let mut pairs = Vec::new();
    let mut covered = BTreeSet::new();
    for (copy_path, source) in &mapping {
        for entry in &set.entries {
            let Some(rest) = entry.instance_path.strip_prefix(copy_path.as_str()) else {
                continue;
            };
            if !(rest.is_empty() || rest.starts_with('/')) {
                continue;
            }
            let live = format!("{source}{rest}");
            if ambiguous.contains(entry.instance_path.as_str()) || ambiguous.contains(live.as_str()) {
                return Ok(Err(json!({"cause": "ambiguous", "path": live})));
            }
            covered.insert(live.clone());
            pairs.push(Pair {
                live,
                copy: Some((entry.class_name.clone(), entry.digest.clone(), entry.instance_path.clone())),
            });
        }
        for entry in &set.entries {
            let path = entry.instance_path.as_str();
            let under = path == source || path.starts_with(&format!("{source}/"));
            if under && !covered.contains(path) && !path.starts_with(&format!("{BACKUP_ROOT}/")) {
                covered.insert(path.to_string());
                pairs.push(Pair { live: path.to_string(), copy: None });
            }
        }
    }
    pairs.sort_by(|a, b| a.live.cmp(&b.live));
    Ok(Ok((pairs, set)))
}

fn checkpoint(a: CheckpointArgs) -> Result<i32> {
    valid_label(&a.label)?;
    let mut rpc = target(&a.studio_id, a.mcp_cmd).connect()?;
    match a.action.as_str() {
        "save" => return save_backup(&mut rpc, &a.studio_id, &a.label, &a.path),
        "restore" | "compare" => ensure!(a.path.is_empty(), "--path applies to save only"),
        other => bail!("unknown checkpoint action {other:?}; use save, restore or compare"),
    }
    let (pairs, set) = match checkpoint_pairs(&mut rpc, &a.label)? {
        Ok(found) => found,
        Err(detail) => return Ok(refuse("refused", detail)),
    };
    let (mut same, mut changed, mut missing, mut added) = (0, Vec::new(), Vec::new(), Vec::new());
    let mut batch = Vec::new();
    for pair in &pairs {
        let live = set.get(&pair.live);
        match (&pair.copy, live) {
            (Some((_, copy_digest, _)), Some(live)) if *copy_digest == live.digest => same += 1,
            (Some((_, _, copy_path)), Some(live)) => {
                changed.push(pair.live.clone());
                let text = set.get(copy_path).map(|e| e.text.to_string()).unwrap_or_default();
                batch.push(BatchEntry {
                    instance_path: pair.live.clone(),
                    expected_digest: Some(live.digest.clone()),
                    new_text: text,
                    create: None,
                });
            }
            (Some((class, _, copy_path)), None) => {
                missing.push(pair.live.clone());
                let text = set.get(copy_path).map(|e| e.text.to_string()).unwrap_or_default();
                batch.push(BatchEntry {
                    instance_path: pair.live.clone(),
                    expected_digest: None,
                    new_text: text,
                    create: Some(Create {
                        class_name: class.clone(),
                        parent: parent_of(&pair.live).unwrap_or_default().to_string(),
                    }),
                });
            }
            (None, _) => added.push(pair.live.clone()),
        }
    }
    let summary = json!({"label": a.label, "same": same, "changed": changed,
                         "missing": missing, "added": added});
    if a.action == "compare" {
        let status = if changed.is_empty() && missing.is_empty() && added.is_empty() {
            "same"
        } else {
            "differs"
        };
        let mut out = json!({"status": status});
        out.as_object_mut().unwrap().extend(summary.as_object().unwrap().clone());
        print(out);
        return Ok(0);
    }
    if !batch.is_empty() {
        commit(&mut rpc, &batch)?;
    }
    let mut out = json!({"status": "restored", "written": changed.len(), "created": missing.len()});
    out.as_object_mut().unwrap().extend(summary.as_object().unwrap().clone());
    print(out);
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// Models

/// A project-relative `.rbxm` path inside a dot folder, where the project file guard allows
/// model files.
fn model_file(root: &Path, name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    let parts: Vec<Component> = path.components().collect();
    ensure!(
        !parts.is_empty() && parts.iter().all(|c| matches!(c, Component::Normal(_))),
        "use a project-relative file path without '..'"
    );
    ensure!(
        name.to_ascii_lowercase().ends_with(".rbxm"),
        "model files use the binary .rbxm format"
    );
    ensure!(
        parts.len() > 1
            && parts[..parts.len() - 1].iter().any(|c| c.as_os_str().to_string_lossy().starts_with('.')),
        "keep model files in a dot folder such as .harness/models/; the project file guard rejects them elsewhere"
    );
    Ok(root.join(path))
}

/// The first script in a decoded model, by instance path.
fn first_script(dom: &rbx_dom_weak::WeakDom) -> Option<String> {
    let mut stack: Vec<(rbx_dom_weak::types::Ref, String)> = dom
        .root()
        .children()
        .iter()
        .map(|r| (*r, String::new()))
        .collect();
    while let Some((id, prefix)) = stack.pop() {
        let instance = dom.get_by_ref(id)?;
        let path = if prefix.is_empty() {
            instance.name.to_string()
        } else {
            format!("{prefix}/{}", instance.name)
        };
        if SCRIPT_CLASSES.contains(&instance.class.as_str()) {
            return Some(path);
        }
        for child in instance.children() {
            stack.push((*child, path.clone()));
        }
    }
    None
}

#[derive(Parser)]
#[command(name = "studio models")]
struct ModelsArgs {
    /// `push` or `pull`.
    action: String,
    /// `push`: the `.rbxm` file. `pull`: the instance path.
    source: String,
    /// `pull`: project-relative `.rbxm` file in a dot folder.
    #[arg(long)]
    out: Option<String>,
    /// `push`: parent instance path.
    #[arg(long)]
    parent: Option<String>,
    /// `push`: swap an existing child of the same name.
    #[arg(long)]
    replace: bool,
    #[arg(long)]
    studio_id: String,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

struct EditTransport {
    rpc: StudioRpc,
    studio_id: String,
}

impl crate::transfer::Transport for EditTransport {
    fn execute(&mut self, code: &str) -> Result<String> {
        self.rpc.execute_write(code, &self.studio_id)
    }
}

fn models(a: ModelsArgs) -> Result<i32> {
    let root = std::env::current_dir()?;
    match a.action.as_str() {
        "pull" => {
            let out = a.out.as_deref().ok_or_else(|| anyhow!("pull needs --out <file.rbxm>"))?;
            let file = model_file(&root, out)?;
            let path = instance_path(&a.source)?;
            let mut rpc = target(&a.studio_id, a.mcp_cmd).connect()?;
            let id = uuid::Uuid::new_v4().simple().to_string();
            let result = pull(&mut rpc, &id, &path);
            let _ = tree(&mut rpc, json!({"op": "clear", "id": id}));
            let bytes = match result? {
                Ok(bytes) => bytes,
                Err(detail) => return Ok(refuse("refused", detail)),
            };
            let dom = rbx_binary::from_reader(bytes.as_slice())
                .map_err(|e| anyhow!("model-unreadable: {e}"))?;
            if let Some(script) = first_script(&dom) {
                return Ok(refuse("refused", json!({"cause": "holds-scripts", "first": script})));
            }
            fs::create_dir_all(file.parent().unwrap())?;
            let temp = file.with_extension("rbxm.tmp");
            fs::write(&temp, &bytes)?;
            fs::rename(&temp, &file)?;
            print(json!({"status": "pulled", "path": path, "out": out, "bytes": bytes.len(),
                         "instances": dom.descendants().count().saturating_sub(1)}));
            Ok(0)
        }
        "push" => {
            let (file, _) = crate::open_project_file(&root, &a.source, MODEL_LIMIT)?;
            let bytes = fs::read(&file)?;
            let dom = rbx_binary::from_reader(bytes.as_slice())
                .map_err(|e| anyhow!("model-unreadable: {e}"))?;
            let roots = dom.root().children();
            let [only] = roots else {
                return Ok(refuse("refused", json!({"cause": "roots", "count": roots.len(),
                    "detail": "a model file holds exactly one root instance"})));
            };
            if let Some(script) = first_script(&dom) {
                return Ok(refuse("refused", json!({"cause": "holds-scripts", "first": script,
                    "detail": "models carry no scripts; scripts are edited in Studio"})));
            }
            let name = dom.get_by_ref(*only).unwrap().name.to_string();
            let parent_text = a.parent.as_deref().ok_or_else(|| anyhow!("push needs --parent <path>"))?;
            let parent: Vec<String> = if parent_text.trim_start().starts_with('[') {
                serde_json::from_str(parent_text)?
            } else {
                parent_text.split('/').map(str::to_string).collect()
            };
            ensure!(!parent.is_empty() && parent.iter().all(|s| !s.is_empty()), "--parent needs instance names");
            let rpc = target(&a.studio_id, a.mcp_cmd).connect()?;
            let mut transport = EditTransport { rpc, studio_id: a.studio_id.clone() };
            let id = uuid::Uuid::new_v4().simple().to_string();
            let built = crate::transfer::Built {
                rbxm: bytes,
                digests: BTreeMap::new(),
                folders: 0,
                skipped: 0,
            };
            let request = crate::transfer::PushRequest {
                id: &id[..16],
                name: &name,
                revision: "",
                parent: &parent,
                replace: a.replace,
                chunk_limit: crate::transfer::CHUNK_LIMIT,
            };
            match crate::transfer::push(&mut transport, &request, &built) {
                Ok(r) => {
                    print(json!({"status": "pushed", "path": r["path"], "bytes": r["bytes"],
                                 "chunks": r["chunks"], "replaced": r["replaced"]}));
                    Ok(0)
                }
                Err(e) => Ok(refuse("refused", json!({"detail": format!("{e:#}")}))),
            }
        }
        other => bail!("unknown models action {other:?}; use push or pull"),
    }
}

fn pull(rpc: &mut StudioRpc, id: &str, path: &str) -> Result<std::result::Result<Vec<u8>, Value>> {
    let started = tree(rpc, json!({"op": "serialize", "id": id, "path": path}))?;
    if started["status"] != "serialized" {
        return Ok(Err(json!({"cause": started["reason"], "scripts": started["scripts"],
            "first": started["first"], "detail": started["detail"]})));
    }
    let total = started["bytes"].as_u64().ok_or_else(|| anyhow!("studio-tree: no byte count"))? as usize;
    ensure!(total as u64 <= MODEL_LIMIT, "model-too-large: {total} bytes");
    let mut bytes = Vec::with_capacity(total);
    while bytes.len() < total {
        let page = tree(rpc, json!({"op": "page", "id": id, "offset": bytes.len(), "size": PAGE_BYTES}))?;
        let data = page["data"].as_str().ok_or_else(|| anyhow!("studio-tree: page without data"))?;
        let decoded = base64::engine::general_purpose::STANDARD.decode(data)?;
        ensure!(!decoded.is_empty(), "studio-tree: empty page at {}", bytes.len());
        bytes.extend_from_slice(&decoded);
    }
    ensure!(bytes.len() == total, "model-length: got {} of {total} bytes", bytes.len());
    Ok(Ok(bytes))
}

// ---------------------------------------------------------------------------------------------
// Attributes

#[derive(Parser)]
#[command(name = "studio attributes")]
struct AttributesArgs {
    /// `audit` or `remove`.
    action: String,
    /// Roots to audit; repeat for more.
    #[arg(long, required = true)]
    path: Vec<String>,
    /// `remove`: remove names no script mentions. Required for remove.
    #[arg(long)]
    unread: bool,
    /// `remove`: names to keep even when unread.
    #[arg(long)]
    keep: Vec<String>,
    /// `remove`: proceed although some scripts read attributes with `GetAttributes()`.
    #[arg(long)]
    allow_dynamic: bool,
    /// `remove`: print the plan without writing.
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    studio_id: String,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

/// Whether `text` names attribute `name` as a quoted string.
fn mentions(text: &str, name: &str) -> bool {
    ['"', '\'', '`'].iter().any(|q| text.contains(&format!("{q}{name}{q}")))
}

fn attributes(a: AttributesArgs) -> Result<i32> {
    let remove = match a.action.as_str() {
        "audit" => false,
        "remove" => true,
        other => bail!("unknown attributes action {other:?}; use audit or remove"),
    };
    ensure!(!remove || a.unread, "remove takes --unread: it removes only names no script mentions");
    let roots: Vec<String> = a.path.iter().map(|p| instance_path(p)).collect::<Result<_>>()?;
    let mut rpc = target(&a.studio_id, a.mcp_cmd).connect()?;
    let audit = tree(&mut rpc, json!({"op": "attributes", "roots": roots}))?;
    let missing: Vec<&Value> = audit["roots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["status"] != "present")
        .collect();
    if !missing.is_empty() {
        return Ok(refuse("missing", json!({"roots": missing})));
    }
    let set = rpc.read_sources(&Scope::Place, &mut SourceCache::new())?;
    let scripts: Vec<_> = set
        .entries
        .iter()
        .filter(|e| !e.instance_path.starts_with(&format!("{BACKUP_ROOT}/")))
        .collect();
    let dynamic: Vec<&str> = scripts
        .iter()
        .filter(|e| e.text.contains("GetAttributes("))
        .map(|e| e.instance_path.as_str())
        .collect();
    let mut rows = Vec::new();
    let mut unread = Vec::new();
    let mut planned = 0;
    for entry in audit["names"].as_array().into_iter().flatten() {
        let name = entry["name"].as_str().unwrap_or_default();
        let harness = name.starts_with("Harness") || name.starts_with("RBX");
        let readers: Vec<&str> = scripts
            .iter()
            .filter(|e| mentions(&e.text, name))
            .map(|e| e.instance_path.as_str())
            .collect();
        let read = harness || !readers.is_empty();
        if !read && !a.keep.iter().any(|k| k == name) {
            unread.push(name.to_string());
            planned += entry["count"].as_u64().unwrap_or(0);
        }
        rows.push(json!({"name": name, "count": entry["count"], "types": entry["types"],
            "example": entry["example"], "read": read, "readers": readers.len(),
            "first_reader": readers.first().copied().or(harness.then_some("harness"))}));
    }
    rows.sort_by(|x, y| x["name"].as_str().cmp(&y["name"].as_str()));
    unread.sort();
    let dynamic_shown: Vec<&str> = dynamic.iter().take(10).copied().collect();
    if !remove {
        print(json!({"status": "audited", "instances": audit["instances"], "names": rows,
                     "unread": unread, "dynamic_readers": dynamic_shown}));
        return Ok(0);
    }
    if unread.is_empty() {
        print(json!({"status": "nothing-to-remove", "names": []}));
        return Ok(0);
    }
    if !dynamic.is_empty() && !a.allow_dynamic {
        return Ok(refuse("refused", json!({"cause": "dynamic-readers", "dynamic_readers": dynamic_shown,
            "detail": "these scripts read attributes with GetAttributes(); review them, then pass --allow-dynamic"})));
    }
    if a.dry_run {
        print(json!({"status": "planned", "names": unread, "attributes": planned}));
        return Ok(0);
    }
    let removals: Vec<RemoveAttributes> = roots
        .iter()
        .map(|root| RemoveAttributes { root: root.clone(), names: unread.clone() })
        .collect();
    let result = rpc.remove_attributes(&removals)?;
    if result.status != crate::studio_link::BatchStatus::Committed {
        return Ok(refuse("refused", json!({"cause": format!("{:?}", result.status),
            "reason": result.reason})));
    }
    print(json!({"status": "removed", "names": unread, "attributes": planned}));
    Ok(0)
}

fn parse<T: Parser>(name: &str, args: &[OsString]) -> std::result::Result<T, i32> {
    let mut argv = vec![OsString::from(name)];
    argv.extend_from_slice(args);
    T::try_parse_from(argv).map_err(|e| {
        let _ = e.print();
        if e.use_stderr() {
            2
        } else {
            0
        }
    })
}

/// Runs `studio backup|checkpoint|models|attributes`.
pub fn run(command: &str, args: &[OsString]) -> Result<i32> {
    environment(match command {
        "backup" => match parse::<BackupArgs>("studio backup", args) {
            Ok(a) => backup(a),
            Err(code) => Ok(code),
        },
        "checkpoint" => match parse::<CheckpointArgs>("studio checkpoint", args) {
            Ok(a) => checkpoint(a),
            Err(code) => Ok(code),
        },
        "models" => match parse::<ModelsArgs>("studio models", args) {
            Ok(a) => models(a),
            Err(code) => Ok(code),
        },
        "attributes" => match parse::<AttributesArgs>("studio attributes", args) {
            Ok(a) => attributes(a),
            Err(code) => Ok(code),
        },
        other => bail!("unknown studio command: {other}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_model_files_and_mentions() {
        assert!(valid_label("before-roof.2").is_ok());
        assert!(valid_label("-x").is_err());
        assert!(valid_label("a/b").is_err());
        let root = Path::new("/p");
        assert!(model_file(root, ".harness/models/A.rbxm").is_ok());
        assert!(model_file(root, "models/A.rbxm").is_err());
        assert!(model_file(root, ".harness/A.rbxmx").is_err());
        assert!(model_file(root, "../.x/A.rbxm").is_err());
        assert!(mentions("x:GetAttribute(\"Tier\")", "Tier"));
        assert!(!mentions("local Tiers = 1", "Tier"));
    }
}
