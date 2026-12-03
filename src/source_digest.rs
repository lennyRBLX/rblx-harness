//! Source digests that Studio and disk compute alike, and Argon project trees resolved to the
//! script files they map. `Codec.digest` in `shared/test_support/Codec.luau` is the Luau twin.
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

const FILE_LIMIT: usize = 20_000;
const DEPTH_LIMIT: usize = 64;

/// FNV-1a 32 over the text with each CRLF read as LF, tagged with the normalized length.
pub fn digest(raw: &[u8]) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    let mut length = 0usize;
    for (i, &byte) in raw.iter().enumerate() {
        if byte == b'\r' && raw.get(i + 1) == Some(&b'\n') {
            continue;
        }
        hash ^= byte as u32;
        hash = hash.wrapping_mul(16_777_619);
        length += 1;
    }
    format!("fnv1a32:{hash:08x}:{length}")
}

/// Whether text has the shape `digest` returns.
pub fn valid_digest(text: &str) -> bool {
    let mut parts = text.split(':');
    matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some("fnv1a32"), Some(hex), Some(len), None)
            if hex.len() == 8
                && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                && !len.is_empty()
                && len.len() <= 12
                && len.bytes().all(|b| b.is_ascii_digit())
    )
}

/// One instance name escaped for a `/`-joined path: `%`, `/`, `|` and bytes outside printable
/// ASCII become `%XX`.
pub fn escape_segment(name: &str) -> String {
    let mut out = String::new();
    for byte in name.bytes() {
        if byte < 32 || byte > 126 || byte == b'%' || byte == b'/' || byte == b'|' {
            out.push_str(&format!("%{byte:02X}"));
        } else {
            out.push(byte as char);
        }
    }
    out
}

/// A script file that an Argon project maps to an instance under the DataModel.
#[derive(Clone, Debug)]
pub struct Mapped {
    /// Instance names from the service down.
    pub instance: Vec<String>,
    pub file: PathBuf,
}

impl Mapped {
    /// The escaped `/`-joined instance path.
    pub fn key(&self) -> String {
        self.instance
            .iter()
            .map(|s| escape_segment(s))
            .collect::<Vec<_>>()
            .join("/")
    }
}

fn script_name(file: &str) -> Option<&str> {
    let stem = file
        .strip_suffix(".luau")
        .or_else(|| file.strip_suffix(".lua"))?;
    Some(
        stem.strip_suffix(".server")
            .or_else(|| stem.strip_suffix(".client"))
            .unwrap_or(stem),
    )
}

fn walk_fs(path: &Path, instance: &[String], out: &mut Vec<Mapped>, depth: usize) -> Result<()> {
    if depth > DEPTH_LIMIT || out.len() > FILE_LIMIT {
        bail!("project mapping exceeds {FILE_LIMIT} files or {DEPTH_LIMIT} levels")
    }
    if path.is_file() {
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(script_name)
            .is_some()
        {
            out.push(Mapped {
                instance: instance.to_vec(),
                file: path.to_owned(),
            });
        }
        return Ok(());
    }
    if !path.is_dir() {
        return Ok(());
    }
    let mut entries: Vec<_> = fs::read_dir(path)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for entry in entries {
        let Some(name) = entry.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if entry.is_dir() {
            let mut child = instance.to_vec();
            child.push(name.to_owned());
            walk_fs(&entry, &child, out, depth + 1)?;
        } else if let Some(script) = script_name(name) {
            if script == "init" {
                out.push(Mapped {
                    instance: instance.to_vec(),
                    file: entry.clone(),
                });
            } else {
                let mut child = instance.to_vec();
                child.push(script.to_owned());
                out.push(Mapped {
                    instance: child,
                    file: entry.clone(),
                });
            }
        }
    }
    Ok(())
}

fn walk_node(
    node: &Value,
    dir: &Path,
    instance: &[String],
    out: &mut Vec<Mapped>,
    depth: usize,
) -> Result<()> {
    let Some(children) = node.as_object() else {
        return Ok(());
    };
    if depth > DEPTH_LIMIT {
        bail!("project tree exceeds {DEPTH_LIMIT} levels")
    }
    if let Some(value) = children.get("$path") {
        let name = value
            .as_str()
            .or_else(|| value["optional"].as_str())
            .context("unsupported project $path")?;
        let target = dir.join(name);
        if name.ends_with(".project.json") && target.is_file() {
            let nested: Value = serde_json::from_slice(&fs::read(&target)?)?;
            let parent = target.parent().unwrap_or(dir).to_owned();
            walk_node(&nested["tree"], &parent, instance, out, depth + 1)?;
        } else {
            walk_fs(&target, instance, out, depth)?;
        }
    }
    for (key, child) in children {
        if !key.starts_with('$') {
            let mut next = instance.to_vec();
            next.push(key.clone());
            walk_node(child, dir, &next, out, depth + 1)?;
        }
    }
    Ok(())
}

/// Every script file one Argon project file maps.
pub fn project_scripts(project: &Path) -> Result<Vec<Mapped>> {
    let doc: Value = serde_json::from_slice(
        &fs::read(project).with_context(|| format!("cannot read {}", project.display()))?,
    )
    .with_context(|| format!("invalid project file {}", project.display()))?;
    let dir = project.parent().unwrap_or(Path::new("."));
    let mut out = Vec::new();
    walk_node(&doc["tree"], dir, &[], &mut out, 0)?;
    Ok(out)
}

/// Script files mapped by each `*.project.json` at the project root, keyed by instance path.
pub fn root_scripts(root: &Path) -> Result<BTreeMap<String, Vec<PathBuf>>> {
    let mut map: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    let mut projects: Vec<_> = fs::read_dir(root)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".project.json"))
        })
        .collect();
    projects.sort();
    for project in projects {
        for mapped in project_scripts(&project)? {
            let files = map.entry(mapped.key()).or_default();
            if !files.contains(&mapped.file) {
                files.push(mapped.file);
            }
        }
    }
    Ok(map)
}

/// Compare recorded `(instance path, digest)` pairs with the files the project maps. Status is
/// `current`, `stale` (a mapped file differs), `unresolved` (no mapped file) or `unrecorded`.
pub fn freshness(root: &Path, recorded: &[(String, String)]) -> Result<Value> {
    if recorded.is_empty() {
        return Ok(json!({"status": "unrecorded", "checked": 0, "stale": [], "unresolved": []}));
    }
    let map = root_scripts(root)?;
    let mut stale = Vec::new();
    let mut unresolved = Vec::new();
    for (instance, expected) in recorded {
        let Some(files) = map.get(instance) else {
            unresolved.push(json!(instance));
            continue;
        };
        let mut disk = Vec::new();
        let mut current = false;
        for file in files {
            let actual = digest(&fs::read(file)?);
            current |= &actual == expected;
            disk.push(json!({
                "path": file.strip_prefix(root).unwrap_or(file).to_string_lossy(),
                "digest": actual,
            }));
        }
        if !current {
            stale.push(json!({"instance": instance, "recorded": expected, "disk": disk}));
        }
    }
    let status = if !stale.is_empty() {
        "stale"
    } else if !unresolved.is_empty() {
        "unresolved"
    } else {
        "current"
    };
    Ok(json!({
        "status": status,
        "checked": recorded.len(),
        "stale": stale,
        "unresolved": unresolved,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_reads_crlf_as_lf_and_matches_the_luau_twin() {
        assert_eq!(digest(b""), "fnv1a32:811c9dc5:0");
        assert_eq!(digest(b"a"), "fnv1a32:e40c292c:1");
        assert_eq!(digest(b"a\r\nb"), digest(b"a\nb"));
        assert_eq!(digest(b"\r\r\n").rsplit(':').next(), Some("2"));
        assert!(valid_digest(&digest(b"return {}")));
        assert!(!valid_digest("fnv1a32:XYZ:1"));
        assert_eq!(escape_segment("a/b%c|\u{7}炎"), "a%2Fb%25c%7C%07%E7%82%8E");
    }
}
