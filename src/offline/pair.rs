//! `inspect diff --left <x> --right <y> [--tokens]`: compares two local sources. Each side is a
//! project file or a Git object named `<rev>:<path>`. Line mode returns hunks; token mode
//! compares Luau tokens, so layout, whitespace and comments do not count. Output goes to stdout
//! and nothing is cached.
use anyhow::{bail, ensure, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;

const LIMIT: usize = 8 * 1024 * 1024;
/// Largest table the exact diff fills; larger changed middles report as one region.
const CELLS: usize = 16_000_000;
const HUNKS: usize = 64;

/// The text of one side: a file under `root`, else a Git blob `<rev>:<path>`.
fn read_side(root: &Path, spec: &str) -> Result<String> {
    let file = root.join(spec);
    let bytes = if !spec.is_empty() && file.is_file() {
        super::relative(root, spec)?;
        std::fs::read(&file)?
    } else if spec.contains(':') {
        super::git(root, &["cat-file", "blob", spec])
            .map_err(|e| anyhow::anyhow!("{spec} is not a project file or Git blob: {e}"))?
    } else {
        bail!("{spec} is not a project file; name a Git blob as <rev>:<path>")
    };
    ensure!(bytes.len() <= LIMIT, "{spec} exceeds 8 MiB");
    String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("{spec} is not UTF-8 text"))
}

/// One Luau token with its 1-based line and column.
#[derive(Debug)]
pub(crate) struct Token<'a> {
    pub text: &'a str,
    pub line: usize,
    pub column: usize,
}

fn long_bracket(bytes: &[u8], at: usize) -> Option<usize> {
    // `[` `=`* `[` opens a long bracket; returns the level.
    if bytes.get(at) != Some(&b'[') {
        return None;
    }
    let mut level = 0;
    while bytes.get(at + 1 + level) == Some(&b'=') {
        level += 1;
    }
    (bytes.get(at + 1 + level) == Some(&b'[')).then_some(level)
}

fn long_end(bytes: &[u8], from: usize, level: usize) -> usize {
    let mut close = vec![b']'];
    close.extend(std::iter::repeat_n(b'=', level));
    close.push(b']');
    bytes[from..]
        .windows(close.len())
        .position(|w| w == close.as_slice())
        .map_or(bytes.len(), |p| from + p + close.len())
}

const OPERATORS: &[&str] = &[
    "...", "..=", "//=", "..", "==", "~=", "<=", ">=", "//", "->", "::", "+=", "-=", "*=", "/=",
    "%=", "^=",
];

/// Luau tokens without whitespace and comments. Strings keep their quotes.
pub(crate) fn tokens(text: &str) -> Vec<Token<'_>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let (mut i, mut line, mut line_start) = (0, 1, 0);
    let advance = |from: usize, to: usize, line: &mut usize, line_start: &mut usize| {
        for (k, b) in bytes[from..to].iter().enumerate() {
            if *b == b'\n' {
                *line += 1;
                *line_start = from + k + 1;
            }
        }
    };
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            advance(i, i + 1, &mut line, &mut line_start);
            i += 1;
            continue;
        }
        let start = i;
        let (start_line, column) = (line, text[line_start..start].chars().count() + 1);
        let end = if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            let end = match long_bracket(bytes, i + 2) {
                Some(level) => long_end(bytes, i + 4 + level, level),
                None => bytes[i..]
                    .iter()
                    .position(|&c| c == b'\n')
                    .map_or(bytes.len(), |p| i + p),
            };
            advance(i, end, &mut line, &mut line_start);
            i = end;
            continue;
        } else if let Some(level) = long_bracket(bytes, i) {
            long_end(bytes, i + 2 + level, level)
        } else if matches!(b, b'"' | b'\'' | b'`') {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] != b {
                j += if bytes[j] == b'\\' { 2 } else { 1 };
            }
            (j + 1).min(bytes.len())
        } else if b.is_ascii_digit() || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            let mut j = i + 1;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric()
                    || bytes[j] == b'_'
                    || bytes[j] == b'.'
                    || ((bytes[j] == b'+' || bytes[j] == b'-')
                        && matches!(bytes[j - 1], b'e' | b'E')
                        && !text[i..j].starts_with("0x")))
            {
                j += 1;
            }
            j
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            j
        } else {
            let op = OPERATORS.iter().find(|op| text[i..].starts_with(*op));
            i + op.map_or_else(|| text[i..].chars().next().map_or(1, char::len_utf8), |op| op.len())
        };
        advance(start, end, &mut line, &mut line_start);
        out.push(Token {
            text: &text[start..end],
            line: start_line,
            column,
        });
        i = end;
    }
    out
}

/// Changed regions of `a` and `b` as `(a_start, a_end, b_start, b_end)`, from a longest common
/// subsequence of the middle left after the common head and tail.
fn regions<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize, usize, usize)> {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a_mid, b_mid) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    if a_mid.is_empty() && b_mid.is_empty() {
        return Vec::new();
    }
    let (n, m) = (a_mid.len(), b_mid.len());
    if n.saturating_mul(m) > CELLS || n == 0 || m == 0 {
        return vec![(head, head + n, head, head + m)];
    }
    // lcs[i][j]: common length of a_mid[i..] and b_mid[j..].
    let mut lcs = vec![0u32; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * (m + 1) + j] = if a_mid[i] == b_mid[j] {
                lcs[(i + 1) * (m + 1) + j + 1] + 1
            } else {
                lcs[(i + 1) * (m + 1) + j].max(lcs[i * (m + 1) + j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut open: Option<(usize, usize)> = None;
    while i < n || j < m {
        if i < n && j < m && a_mid[i] == b_mid[j] {
            if let Some((si, sj)) = open.take() {
                out.push((head + si, head + i, head + sj, head + j));
            }
            i += 1;
            j += 1;
            continue;
        }
        open.get_or_insert((i, j));
        if j >= m || (i < n && lcs[(i + 1) * (m + 1) + j] >= lcs[i * (m + 1) + j + 1]) {
            i += 1;
        } else {
            j += 1;
        }
    }
    if let Some((si, sj)) = open {
        out.push((head + si, head + n, head + sj, head + m));
    }
    out
}

/// Characters of hunk text a report may still print.
pub(super) struct Budget(usize);

impl Budget {
    /// A budget of `max_chars` characters.
    pub(super) fn new(max_chars: usize) -> Self {
        Self(max_chars)
    }

    /// The part of `text` that fits, and the number of characters cut.
    fn clip(&mut self, text: &str) -> (String, usize) {
        let kept: String = text.chars().take(self.0).collect();
        let count = kept.chars().count();
        self.0 -= count;
        (kept, text.chars().count() - count)
    }
}

/// The hunks of two line lists and what was left out of them.
pub(super) struct LineHunks {
    pub hunks: Vec<Value>,
    pub found: usize,
    pub omitted_hunks: usize,
    pub omitted_chars: usize,
}

/// Compares two line lists whose first lines have the number `first`.
pub(super) fn line_hunks<T: PartialEq + std::fmt::Display>(
    a: &[T],
    b: &[T],
    first: usize,
    budget: &mut Budget,
) -> LineHunks {
    let found = regions(a, b);
    let mut omitted_chars = 0;
    let mut hunks = Vec::new();
    for &(a0, a1, b0, b1) in found.iter().take(HUNKS) {
        let mut text = String::new();
        for line in &a[a0..a1] {
            text.push_str(&format!("-{line}\n"));
        }
        for line in &b[b0..b1] {
            text.push_str(&format!("+{line}\n"));
        }
        let (diff, lost) = budget.clip(&text);
        omitted_chars += lost;
        hunks.push(json!({"left_line": a0 + first, "right_line": b0 + first,
            "removed": a1 - a0, "added": b1 - b0, "diff": diff}));
    }
    LineHunks {
        hunks,
        found: found.len(),
        omitted_hunks: found.len().saturating_sub(HUNKS),
        omitted_chars,
    }
}

fn side(spec: &str, text: &str) -> Value {
    json!({"source": spec, "sha256": hex::encode(Sha256::digest(text.as_bytes())),
           "lines": text.lines().count()})
}

/// Compares `left` and `right` under `root`; `max_chars` bounds the hunk text returned.
pub(crate) fn compare(
    root: &Path,
    left: &str,
    right: &str,
    by_tokens: bool,
    max_chars: usize,
) -> Result<Value> {
    let (a, b) = (read_side(root, left)?, read_side(root, right)?);
    let mut report = json!({"schema": "harness-pair-diff-v1",
        "mode": if by_tokens { "tokens" } else { "lines" },
        "left": side(left, &a), "right": side(right, &b)});
    let mut budget = Budget::new(max_chars);
    let mut hunks = Vec::new();
    let mut omitted_chars = 0;
    let found = if by_tokens {
        let (ta, tb) = (tokens(&a), tokens(&b));
        report["left"]["tokens"] = json!(ta.len());
        report["right"]["tokens"] = json!(tb.len());
        let ka: Vec<&str> = ta.iter().map(|t| t.text).collect();
        let kb: Vec<&str> = tb.iter().map(|t| t.text).collect();
        let found = regions(&ka, &kb);
        let at = |list: &[Token], index: usize| {
            list.get(index)
                .or(list.last())
                .map_or("1:1".to_string(), |t| format!("{}:{}", t.line, t.column))
        };
        for &(a0, a1, b0, b1) in found.iter().take(HUNKS) {
            let (removed, lost_removed) = budget.clip(&ka[a0..a1].join(" "));
            let (added, lost_added) = budget.clip(&kb[b0..b1].join(" "));
            omitted_chars += lost_removed + lost_added;
            hunks.push(json!({"left": at(&ta, a0), "right": at(&tb, b0),
                "removed": removed, "added": added}));
        }
        found.len()
    } else {
        let (la, lb): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
        let lines = line_hunks(&la, &lb, 1, &mut budget);
        hunks = lines.hunks;
        omitted_chars = lines.omitted_chars;
        lines.found
    };
    report["equal"] = json!(found == 0);
    report["changes"] = json!(found);
    report["hunks"] = json!(hunks);
    report["omitted_hunks"] = json!(found.saturating_sub(HUNKS));
    report["omitted_chars"] = json!(omitted_chars);
    report["preview_complete"] = json!(found <= HUNKS && omitted_chars == 0);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_skip_layout_and_comments() {
        let a: Vec<_> = tokens("local x = 1 -- one\nreturn x..'a'")
            .into_iter()
            .map(|t| t.text)
            .collect();
        assert_eq!(a, ["local", "x", "=", "1", "return", "x", "..", "'a'"]);
        let b = tokens("--[[ block\n]] local s = [[a\nb]]\nx += 0x1F");
        assert_eq!(b[0].text, "local");
        assert_eq!((b[0].line, b[0].column), (2, 4));
        assert_eq!(b[3].text, "[[a\nb]]");
        assert_eq!((b[4].line, b[5].text), (4, "+="));
    }

    #[test]
    fn regions_follow_the_common_subsequence() {
        let a = ["a", "b", "c", "d", "e"];
        let b = ["a", "x", "c", "d", "y", "e"];
        assert_eq!(regions(&a, &b), vec![(1, 2, 1, 2), (4, 4, 4, 5)]);
        assert!(regions(&a, &a).is_empty());
    }
}
