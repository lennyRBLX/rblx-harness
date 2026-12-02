use super::{execute, sourcemap_command};
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use walkdir::WalkDir;

// Keep only the last map. Each request gets its own temporary copy to pass to luau-lsp.
struct CachedMap {
    fingerprint: [u8; 32],
    bytes: Arc<[u8]>,
}
static PREVIOUS: Mutex<Option<CachedMap>> = Mutex::new(None);

fn mounted_paths(node: &Value, dir: &Path, paths: &mut Vec<(PathBuf, bool)>) -> Result<()> {
    let Some(children) = node.as_object() else {
        return Ok(());
    };
    if let Some(value) = children.get("$path") {
        let (name, optional) = match value.as_str() {
            Some(name) => (name, false),
            None => (
                value["optional"]
                    .as_str()
                    .context("unsupported project $path")?,
                true,
            ),
        };
        paths.push((dir.join(name), optional));
    }
    for (key, child) in children {
        if !key.starts_with('$') {
            mounted_paths(child, dir, paths)?;
        }
    }
    Ok(())
}

fn fingerprint(root: &Path, project: &Path) -> Result<[u8; 32]> {
    let mut hash = Sha256::new();
    let mut projects = vec![project.to_owned()];
    let mut seen = BTreeSet::new();
    let mut files = 0usize;
    while let Some(project) = projects.pop() {
        if !seen.insert(project.clone()) {
            continue;
        }
        ensure!(
            fs::metadata(&project)?.len() <= 8 * 1024 * 1024,
            "project mapping exceeds 8 MiB"
        );
        let raw = fs::read(&project)?;
        hash.update(project.as_os_str().as_encoded_bytes());
        hash.update(Sha256::digest(&raw));
        let mapping: Value = serde_json::from_slice(&raw)?;
        let mut mounts = Vec::new();
        mounted_paths(
            mapping.get("tree").context("project mapping has no tree")?,
            project.parent().unwrap(),
            &mut mounts,
        )?;
        for (mount, optional) in mounts {
            match fs::metadata(&mount) {
                Err(error) if optional && error.kind() == std::io::ErrorKind::NotFound => continue,
                other => {
                    other.with_context(|| {
                        format!("project mount is unavailable: {}", mount.display())
                    })?;
                }
            }
            for entry in WalkDir::new(&mount).follow_links(true).sort_by_file_name() {
                let entry = entry?;
                files += 1;
                ensure!(
                    files <= 150_000,
                    "place mapping exceeds 150,000 entries; narrow the project mapping"
                );
                let path = entry.path().canonicalize()?;
                ensure!(
                    path.starts_with(root),
                    "project mount is outside the project: {}",
                    entry.path().display()
                );
                hash.update(entry.path().as_os_str().as_encoded_bytes());
                hash.update([0]);
                hash.update(path.as_os_str().as_encoded_bytes());
                hash.update([0]);
                if entry.file_type().is_dir() {
                    hash.update(b"dir\0");
                    continue;
                }
                if !entry.file_type().is_file() {
                    bail!("unexpected file type in place mapping");
                }
                if path
                    .file_name()
                    .is_some_and(|p| p.to_string_lossy().ends_with(".project.json"))
                {
                    projects.push(path);
                } else if path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().ends_with(".meta.json"))
                {
                    ensure!(
                        entry.metadata()?.len() <= 8 * 1024 * 1024,
                        "mapped metadata exceeds 8 MiB"
                    );
                    hash.update(Sha256::digest(fs::read(path)?));
                } else if !matches!(
                    path.extension().and_then(|e| e.to_str()),
                    Some("lua" | "luau")
                ) {
                    // Metadata, models and other mapped assets can affect the instance tree.
                    let stat = entry.metadata()?;
                    hash.update(stat.len().to_le_bytes());
                    let modified = stat.modified()?.duration_since(std::time::UNIX_EPOCH)?;
                    hash.update(modified.as_nanos().to_le_bytes());
                }
            }
        }
    }
    Ok(hash.finalize().into())
}

pub(super) fn prepare(root: &Path, project: &Path, dest: &Path) -> Result<()> {
    let argon = crate::toolchain::pinned_tool("argon")?;
    let key = fingerprint(root, project)?;
    let cached = PREVIOUS
        .lock()
        .unwrap()
        .as_ref()
        .filter(|entry| entry.fingerprint == key)
        .map(|entry| Arc::clone(&entry.bytes));
    if let Some(bytes) = cached {
        fs::write(dest, bytes)?;
        return Ok(());
    }
    let mut cmd = sourcemap_command(&argon, project, dest);
    cmd.current_dir(project.parent().unwrap());
    let (status, text) = execute(cmd, "Argon sourcemap")?;
    ensure!(
        status.success() && dest.is_file(),
        "Argon could not generate the place sourcemap: {}",
        text.trim().chars().take(500).collect::<String>()
    );
    ensure!(
        fs::metadata(dest)?.len() <= 16 * 1024 * 1024,
        "Argon sourcemap exceeds 16 MiB"
    );
    // A map generated across a concurrent tree change is useful only after a fresh request.
    ensure!(
        fingerprint(root, project)? == key,
        "place mapping changed during analysis; retry the request"
    );
    *PREVIOUS.lock().unwrap() = Some(CachedMap {
        fingerprint: key,
        bytes: Arc::from(fs::read(dest)?),
    });
    Ok(())
}
