//! Guard 1: canonical harness sources name no file-sync tool, project file or file-tree path.
//! Scripts live in Studio only, so a hit is a leftover of the retired file layout.
use regex::Regex;
use std::{fs, path::Path};

/// Roots scanned from the harness checkout; `proposals/` and generated folders stay out.
const ROOTS: &[&str] = &[
    "src", "tools", "shared", "anthropic", "openai", "tests", "TOOLS.md", "README.md",
    "AGENTS.md", "Cargo.toml",
];

/// Folders under the roots that hold no canonical source: downloaded binaries and this file's
/// own term list.
const SKIPPED: &[&str] = &["tools/bin", "tests/native_no_sync.rs"];

/// (path prefix, term) pairs that may name a banned term, each for a reason kept beside it.
const ALLOWED: &[(&str, &str)] = &[
    // Package transfer reads the `default.project.json` that vendored Wally packages ship.
    ("src/transfer.rs", ".project.json"),
    // luau-lsp names its project mapping setting `sourcemap`.
    ("src/lsp/", "sourcemap"),
    // The language-server parity oracle passes the same option to `luau-lsp analyze`.
    ("tests/native_lsp.rs", "sourcemap"),
    // Guard 3 refuses project and mapping files by name, and its tests create them.
    ("src/guards.rs", ".project.json"),
    ("src/guards.rs", "sourcemap"),
    ("tests/native_guards.rs", ".project.json"),
    ("tests/native_guards.rs", "sourcemap"),
    // Engine API definitions list every service, this one included.
    ("tools/globalTypes.d.luau", "InstanceFileSyncService"),
];

fn terms() -> Vec<(&'static str, Regex)> {
    [
        ("argon", r"(?i)\bargon\b"),
        ("rojo", r"(?i)\brojo\b"),
        (".project.json", r"(?i)\.project\.json"),
        ("sourcemap", r"(?i)sourcemap"),
        ("shared/src", r"(?i)\bshared/src\b"),
        ("places/", r"(?i)(?:^|[^A-Za-z0-9_])places/"),
        ("Script Sync", r"(?i)\bscript\s+sync\b"),
        ("InstanceFileSyncService", r"(?i)InstanceFileSyncService"),
    ]
    .into_iter()
    .map(|(name, pattern)| (name, Regex::new(pattern).unwrap()))
    .collect()
}

fn allowed(path: &str, term: &str) -> bool {
    ALLOWED
        .iter()
        .any(|(prefix, allowed)| *allowed == term && path.starts_with(prefix))
}

/// Every `path:line: term: text` hit under the canonical roots of `root`.
fn hits(root: &Path) -> Vec<String> {
    let terms = terms();
    let mut out = Vec::new();
    for name in ROOTS {
        if !root.join(name).exists() {
            continue;
        }
        for entry in walkdir::WalkDir::new(root.join(name)).sort_by_file_name() {
            let entry = entry.unwrap();
            let rel = entry
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if !entry.file_type().is_file() || SKIPPED.iter().any(|s| rel.starts_with(s)) {
                continue;
            }
            let Ok(text) = fs::read_to_string(entry.path()) else {
                continue;
            };
            for (number, line) in text.lines().enumerate() {
                for (term, pattern) in &terms {
                    if pattern.is_match(line) && !allowed(&rel, term) {
                        let shown: String = line.trim().chars().take(120).collect();
                        out.push(format!("{rel}:{}: {term}: {shown}", number + 1));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn no_sync_canonical_sources_never_name_file_sync_tools_or_paths() {
    let hits = hits(Path::new(env!("CARGO_MANIFEST_DIR")));
    for hit in &hits {
        println!("no-sync|HIT|{hit}");
    }
    assert!(hits.is_empty(), "{} banned-term hits; see no-sync|HIT lines", hits.len());
}

#[test]
fn no_sync_scanner_finds_terms_and_honors_the_allow_list() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src/lsp")).unwrap();
    fs::create_dir_all(root.join("tools/bin")).unwrap();
    fs::write(root.join("src/a.rs"), "// Rojo\nlet x = \"default.project.json\";\nreplaces/ ok\n").unwrap();
    fs::write(root.join("src/lsp/b.rs"), "\"sourcemap\": true\n").unwrap();
    fs::write(root.join("src/transfer.rs"), "default.project.json\nargon\n").unwrap();
    fs::write(root.join("tools/bin/argon"), "argon").unwrap();
    fs::write(root.join("README.md"), "Open places/Lobby with Script Sync\n").unwrap();
    assert_eq!(
        hits(root),
        vec![
            "src/a.rs:1: rojo: // Rojo",
            "src/a.rs:2: .project.json: let x = \"default.project.json\";",
            "src/transfer.rs:2: argon: argon",
            "README.md:1: places/: Open places/Lobby with Script Sync",
            "README.md:1: Script Sync: Open places/Lobby with Script Sync",
        ]
    );
}
