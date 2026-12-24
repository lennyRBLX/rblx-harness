//! Open documents of one place's server, kept in step with Studio. Texts live only in memory.
use super::paths;
use super::server::LspChild;
use crate::source::{SourceEntry, SourceSet};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Map, Value};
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

/// The scripts a search or listing covers.
pub struct Selection<'d> {
    pub scripts: Vec<(&'d str, &'d Doc)>,
    /// Vendored scripts left out.
    pub vendored_skipped: usize,
}

/// Paths a result lists under one of its notes.
const NOTED: usize = 50;

#[derive(Default, Debug)]
pub struct Docs {
    /// Scripts by instance path, each with the text the script editor shows.
    pub open: BTreeMap<String, Doc>,
    /// Paths that several sibling scripts share; none of them is open.
    pub ambiguous: BTreeSet<String>,
    /// Scripts whose text is not UTF-8; none of them is open.
    pub not_utf8: BTreeSet<String>,
    /// Stored source digest of each open script whose text is an open draft.
    pub drafts: BTreeMap<String, String>,
}

impl Docs {
    /// Every script path of the place, open or not.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.open
            .keys()
            .chain(&self.ambiguous)
            .chain(&self.not_utf8)
            .map(String::as_str)
    }

    /// The open script at `path`, or an error that says why there is none.
    pub fn script(&self, path: &str) -> Result<&Doc> {
        paths::check_instance_path(path)?;
        if self.ambiguous.contains(path) {
            bail!("ambiguous: several sibling scripts share {path}; rename one in Studio, then retry")
        }
        if self.not_utf8.contains(path) {
            bail!("not-utf8: {path} holds bytes that are not UTF-8, so its text cannot be read; replace them in Studio, then retry")
        }
        self.open.get(path).ok_or_else(|| {
            anyhow!("not-found: no script at {path}; join instance names from the service with `/`, such as ServerScriptService/Main")
        })
    }

    /// The open scripts at or under the folder or script `args.root` names, or all of them, in
    /// path order. Vendored ones, under a path in `vendored` or an `_Index` folder, stay out
    /// unless `args.vendored` is true or the root lies in such a folder.
    pub fn select(
        &self,
        args: &Value,
        vendored: &BTreeMap<String, String>,
    ) -> Result<Selection<'_>> {
        let root = match args["root"].as_str() {
            Some(text) => {
                let known = paths::with_ancestors(self.paths());
                let spec = paths::parse_spec(text)?;
                match &spec {
                    paths::PathSpec::Exact(path) if !known.contains(path) => {
                        bail!("not-found: no script at or under {path}")
                    }
                    _ => Some(paths::resolve(&spec, known.iter().map(String::as_str))?),
                }
            }
            None => None,
        };
        let is_vendored = |path: &str| crate::docs::is_vendored(vendored, path);
        let all = args["vendored"] == true || root.as_deref().is_some_and(is_vendored);
        let mut out = Selection {
            scripts: Vec::new(),
            vendored_skipped: 0,
        };
        for (path, doc) in &self.open {
            if root.as_deref().is_some_and(|root| !paths::under(path, root)) {
                continue;
            }
            if all || !is_vendored(path) {
                out.scripts.push((path, doc));
            } else {
                out.vendored_skipped += 1;
            }
        }
        Ok(out)
    }

    /// Digest of the stored source of an open script, which a write expects.
    pub fn stored_digest<'a>(&'a self, path: &str, doc: &'a Doc) -> &'a str {
        self.drafts.get(path).unwrap_or(&doc.digest)
    }

    /// What a result says about the place's scripts: `drafts` read in place of their stored
    /// source and `not_utf8` scripts left out, each only when there are any. A list past
    /// `NOTED` paths is cut and `<name>_total` counts it.
    pub fn notes(&self) -> Map<String, Value> {
        let mut out = Map::new();
        let drafts: Vec<&String> = self.drafts.keys().collect();
        for (name, paths) in [("drafts", drafts), ("not_utf8", self.not_utf8.iter().collect())] {
            if !paths.is_empty() {
                out.insert(name.into(), json!(paths[..paths.len().min(NOTED)]));
            }
            if paths.len() > NOTED {
                out.insert(format!("{name}_total"), json!(paths.len()));
            }
        }
        out
    }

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
    /// Paths several scripts share, in `set` or in `ambiguous`, are closed and listed.
    pub fn reconcile_full(
        &mut self,
        server: &LspChild,
        root: &Path,
        set: &SourceSet,
        mut ambiguous: BTreeSet<String>,
    ) -> Result<SyncCounts> {
        let mut counts = SyncCounts::default();
        ambiguous.extend(set.ambiguous().into_iter().map(str::to_string));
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
