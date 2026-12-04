//! Open documents of one place's server, kept in step with Studio. Texts live only in memory.
use super::paths;
use super::server::LspChild;
use crate::source::{SourceEntry, SourceSet};
use anyhow::Result;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    path::Path,
    sync::Arc,
};

pub struct Doc {
    pub version: i64,
    pub digest: String,
    pub class_name: String,
    pub text: Arc<str>,
}

impl fmt::Debug for Doc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Doc")
            .field("version", &self.version)
            .field("digest", &self.digest)
            .field("bytes", &self.text.len())
            .finish()
    }
}

/// Counts of one reconcile pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SyncCounts {
    pub opened: usize,
    pub changed: usize,
    pub closed: usize,
}

#[derive(Default, Debug)]
pub struct Docs {
    pub open: BTreeMap<String, Doc>,
    /// Paths that several sibling scripts share; none of them is open.
    pub ambiguous: BTreeSet<String>,
}

impl Docs {
    fn open_doc(
        &mut self,
        server: &LspChild,
        root: &Path,
        entry: &SourceEntry,
        counts: &mut SyncCounts,
    ) -> Result<()> {
        let uri = paths::script_uri(root, &entry.instance_path);
        match self.open.get_mut(&entry.instance_path) {
            Some(doc) if doc.digest == entry.digest => {}
            Some(doc) => {
                doc.version += 1;
                doc.digest = entry.digest.clone();
                doc.text = Arc::clone(&entry.text);
                doc.class_name = entry.class_name.clone();
                server.notify(
                    "textDocument/didChange",
                    json!({
                        "textDocument": {"uri": uri, "version": doc.version},
                        "contentChanges": [{"text": &*entry.text}]
                    }),
                )?;
                counts.changed += 1;
            }
            None => {
                server.notify(
                    "textDocument/didOpen",
                    json!({"textDocument": {
                        "uri": uri, "languageId": "luau", "version": 1, "text": &*entry.text
                    }}),
                )?;
                self.open.insert(
                    entry.instance_path.clone(),
                    Doc {
                        version: 1,
                        digest: entry.digest.clone(),
                        class_name: entry.class_name.clone(),
                        text: Arc::clone(&entry.text),
                    },
                );
                counts.opened += 1;
            }
        }
        Ok(())
    }

    pub fn close(
        &mut self,
        server: &LspChild,
        root: &Path,
        path: &str,
        counts: &mut SyncCounts,
    ) -> Result<()> {
        if self.open.remove(path).is_some() {
            server.notify(
                "textDocument/didClose",
                json!({"textDocument": {"uri": paths::script_uri(root, path)}}),
            )?;
            counts.closed += 1;
        }
        Ok(())
    }

    /// Makes the open set equal `set`: opens new scripts, changes edited ones, closes the rest.
    /// Paths several scripts share are closed and listed as ambiguous.
    pub fn reconcile_full(
        &mut self,
        server: &LspChild,
        root: &Path,
        set: &SourceSet,
    ) -> Result<SyncCounts> {
        let mut counts = SyncCounts::default();
        let ambiguous: BTreeSet<String> = set.ambiguous().into_iter().map(str::to_string).collect();
        let wanted: BTreeSet<&str> = set
            .entries
            .iter()
            .map(|e| e.instance_path.as_str())
            .filter(|p| !ambiguous.contains(*p))
            .collect();
        let stale: Vec<String> = self
            .open
            .keys()
            .filter(|p| !wanted.contains(p.as_str()))
            .cloned()
            .collect();
        for path in stale {
            self.close(server, root, &path, &mut counts)?;
        }
        for entry in &set.entries {
            if !ambiguous.contains(&entry.instance_path) {
                self.open_doc(server, root, entry, &mut counts)?;
            }
        }
        self.ambiguous = ambiguous;
        Ok(counts)
    }

    /// Applies a partial read: entries at `paths` are opened or changed; other entries the read
    /// returned (scripts nested under a changed script) are ignored.
    pub fn reconcile_paths(
        &mut self,
        server: &LspChild,
        root: &Path,
        set: &SourceSet,
        paths: &BTreeSet<String>,
    ) -> Result<SyncCounts> {
        let mut counts = SyncCounts::default();
        let ambiguous: BTreeSet<&str> = set.ambiguous().into_iter().collect();
        for entry in &set.entries {
            if !paths.contains(&entry.instance_path) {
                continue;
            }
            if ambiguous.contains(entry.instance_path.as_str()) {
                self.close(server, root, &entry.instance_path, &mut counts)?;
                self.ambiguous.insert(entry.instance_path.clone());
                continue;
            }
            self.ambiguous.remove(&entry.instance_path);
            self.open_doc(server, root, entry, &mut counts)?;
        }
        Ok(counts)
    }

    /// Replaces one open document's text after the harness wrote it to Studio.
    pub fn replace(
        &mut self,
        server: &LspChild,
        root: &Path,
        path: &str,
        text: &str,
    ) -> Result<()> {
        let entry = SourceEntry {
            instance_path: path.to_string(),
            class_name: self
                .open
                .get(path)
                .map_or_else(|| "ModuleScript".to_string(), |d| d.class_name.clone()),
            run_context: None,
            digest: crate::source_digest::digest(text.as_bytes()),
            text: Arc::from(text),
        };
        self.open_doc(server, root, &entry, &mut SyncCounts::default())
    }
}
