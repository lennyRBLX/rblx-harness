//! Relative links in a project's Markdown files: each must name an existing file, and a
//! `#fragment` must name a heading or HTML anchor in its target. `harness check project` reports
//! the rest.
use regex::Regex;
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
};

/// Files larger than this are skipped.
const MAX_BYTES: u64 = 1024 * 1024;
/// At most this many Markdown files are read.
const MAX_FILES: usize = 4000;

/// GitHub's heading anchor: lowercase, punctuation dropped, spaces as hyphens.
pub fn anchor(heading: &str) -> String {
    let text = heading.trim().trim_end_matches('#').trim();
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            out.extend(ch.to_lowercase());
        } else if ch == ' ' {
            out.push('-');
        }
    }
    out
}

/// Markdown files outside dot folders, the harness checkout and dependency folders.
fn markdown_files(root: &Path) -> Vec<PathBuf> {
    let skip = ["rblx-harness", "node_modules", "target", "Packages"];
    walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            e.depth() == 0
                || !(e.file_name().to_string_lossy().starts_with('.')
                    || (e.file_type().is_dir()
                        && skip.contains(&e.file_name().to_string_lossy().as_ref())))
        })
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_type().is_file()
                && e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))
        })
        .map(|e| e.into_path())
        .take(MAX_FILES)
        .collect()
}

/// Text outside fenced code blocks and inline code, line by line.
fn prose_lines(text: &str) -> Vec<(usize, String)> {
    let inline = Regex::new(r"`[^`]*`").unwrap();
    let mut fenced = false;
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            out.push((index + 1, inline.replace_all(line, "").into_owned()));
        }
    }
    out
}

fn anchors(text: &str) -> Vec<String> {
    let heading = Regex::new(r"^#{1,6}\s+(.+)$").unwrap();
    let html = Regex::new(r#"<a\s+(?:name|id)="([^"]+)""#).unwrap();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        out.extend(html.captures_iter(line).map(|c| c[1].to_lowercase()));
        if let Some(c) = heading.captures(line.trim_end()) {
            let base = anchor(&c[1]);
            let count = seen.entry(base.clone()).or_insert(0);
            out.push(if *count == 0 {
                base.clone()
            } else {
                format!("{base}-{count}")
            });
            *count += 1;
        }
    }
    out
}

fn read(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    (meta.len() <= MAX_BYTES)
        .then(|| fs::read_to_string(path).ok())
        .flatten()
}

/// One error per broken relative link or fragment in the project's Markdown files.
pub fn check(root: &Path) -> Vec<String> {
    let link = Regex::new(r#"\[[^\]]*\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)"#).unwrap();
    let reference = Regex::new(r"^\s{0,3}\[[^\]]+\]:\s+<?(\S+?)>?(?:\s|$)").unwrap();
    let mut cache: HashMap<PathBuf, Option<Vec<String>>> = HashMap::new();
    let mut errors = Vec::new();
    for file in markdown_files(root) {
        let Some(text) = read(&file) else {
            continue;
        };
        let name = file.strip_prefix(root).unwrap_or(&file).to_string_lossy().into_owned();
        for (line, prose) in prose_lines(&text) {
            let targets = link
                .captures_iter(&prose)
                .chain(reference.captures_iter(&prose))
                .map(|c| c[1].to_string())
                .collect::<Vec<_>>();
            for target in targets {
                if target.contains("://")
                    || target.starts_with("mailto:")
                    || target.starts_with('/')
                    || target.starts_with('~')
                {
                    continue;
                }
                let (path, fragment) = match target.split_once('#') {
                    Some((p, f)) => (p, Some(f)),
                    None => (target.as_str(), None),
                };
                let decoded = path.replace("%20", " ");
                let resolved = if decoded.is_empty() {
                    file.clone()
                } else {
                    file.parent().unwrap_or(root).join(&decoded)
                };
                // Links that leave the project name other checkouts; they are not checked.
                if !normalize(&resolved).starts_with(root) {
                    continue;
                }
                if !resolved.exists() {
                    errors.push(format!("doc link: {name}:{line} names {target}, which is absent"));
                    continue;
                }
                let Some(fragment) = fragment.filter(|f| !f.is_empty()) else {
                    continue;
                };
                let is_markdown = resolved
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("md"));
                if !is_markdown {
                    continue;
                }
                let known = cache
                    .entry(normalize(&resolved))
                    .or_insert_with(|| read(&resolved).map(|t| anchors(&t)));
                if let Some(known) = known {
                    let wanted = fragment.to_lowercase().replace("%20", "-");
                    if !known.iter().any(|a| *a == wanted) {
                        errors.push(format!(
                            "doc link: {name}:{line} names {target}, whose heading is absent"
                        ));
                    }
                }
            }
        }
    }
    errors
}

/// `path` with `.` and `..` resolved lexically.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}
