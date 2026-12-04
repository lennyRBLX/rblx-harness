//! Script source read from Studio, held only in memory. Nothing here writes to disk: no
//! `Serialize`, no path API, and `Debug` prints lengths and digests instead of text.
use crate::source_digest::digest;
use std::{collections::HashMap, fmt, sync::Arc};

/// The instances a read covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The script-bearing services of the place.
    Place,
    /// Escaped instance paths (`Codec.instancePath` form); each root and its descendants.
    Roots(Vec<String>),
}

impl Scope {
    pub(crate) fn roots(&self) -> &[String] {
        match self {
            Scope::Place => &[],
            Scope::Roots(roots) => roots,
        }
    }
}

/// One script as Studio held it at read time.
#[derive(Clone, PartialEq, Eq)]
pub struct SourceEntry {
    /// Escaped `/`-joined instance path from the service down.
    pub instance_path: String,
    pub class_name: String,
    /// `RunContext` name for `Script` and `LocalScript`; `None` for `ModuleScript`.
    pub run_context: Option<String>,
    /// `source_digest::digest` of `text`.
    pub digest: String,
    pub text: Arc<str>,
}

impl fmt::Debug for SourceEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceEntry")
            .field("instance_path", &self.instance_path)
            .field("class_name", &self.class_name)
            .field("run_context", &self.run_context)
            .field("digest", &self.digest)
            .field("bytes", &self.text.len())
            .finish()
    }
}

/// Scripts of one place, sorted by instance path. Sibling scripts with the same name share a
/// path; `ambiguous` lists them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceSet {
    pub place_id: u64,
    pub entries: Vec<SourceEntry>,
}

impl SourceSet {
    /// The single entry at `instance_path`, or `None` when it is absent or ambiguous.
    pub fn get(&self, instance_path: &str) -> Option<&SourceEntry> {
        let mut matches = self
            .entries
            .iter()
            .filter(|e| e.instance_path == instance_path);
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }

    /// Instance paths that more than one entry shares.
    pub fn ambiguous(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for pair in self.entries.windows(2) {
            if pair[0].instance_path == pair[1].instance_path
                && out.last() != Some(&pair[0].instance_path.as_str())
            {
                out.push(&pair[0].instance_path);
            }
        }
        out
    }

    /// Total text bytes.
    pub fn bytes(&self) -> usize {
        self.entries.iter().map(|e| e.text.len()).sum()
    }
}

/// Texts keyed by digest, kept for a session so later reads fetch only changed scripts.
#[derive(Default, Clone)]
pub struct SourceCache {
    texts: HashMap<String, Arc<str>>,
}

impl fmt::Debug for SourceCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceCache")
            .field("texts", &self.texts.len())
            .finish()
    }
}

impl SourceCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores `text` under its own digest and returns that digest.
    pub fn insert(&mut self, text: &str) -> String {
        let key = digest(text.as_bytes());
        self.texts
            .entry(key.clone())
            .or_insert_with(|| Arc::from(text));
        key
    }

    pub fn get(&self, digest: &str) -> Option<Arc<str>> {
        self.texts.get(digest).cloned()
    }

    pub fn contains(&self, digest: &str) -> bool {
        self.texts.contains_key(digest)
    }

    pub fn len(&self) -> usize {
        self.texts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.texts.is_empty()
    }

    /// Keeps only the digests `keep` names.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.texts.retain(|k, _| keep(k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, text: &str) -> SourceEntry {
        SourceEntry {
            instance_path: path.into(),
            class_name: "ModuleScript".into(),
            run_context: None,
            digest: digest(text.as_bytes()),
            text: Arc::from(text),
        }
    }

    #[test]
    fn get_refuses_ambiguous_paths_and_debug_hides_text() {
        let set = SourceSet {
            place_id: 1,
            entries: vec![
                entry("A/B", "x"),
                entry("A/B", "y"),
                entry("A/C", "secret-text"),
            ],
        };
        assert!(set.get("A/B").is_none());
        assert_eq!(set.get("A/C").unwrap().text.as_ref(), "secret-text");
        assert_eq!(set.ambiguous(), vec!["A/B"]);
        assert!(!format!("{set:?}").contains("secret-text"));
        let mut cache = SourceCache::new();
        let key = cache.insert("secret-text");
        assert_eq!(key, set.entries[2].digest);
        assert!(!format!("{cache:?}").contains("secret-text"));
    }
}
