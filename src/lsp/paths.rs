//! Instance paths, virtual script paths, document URIs and position conversion.
//!
//! An instance path is the escaped `/`-joined path from the service down (`Codec.instancePath`
//! form). The companion plugin gives each script the virtual path `studio/<instance path>.luau`,
//! resolved against the server's workspace root. A URI percent-encodes that path again, so an
//! escaped `%2F` in a name becomes `%252F` in the URI.
use anyhow::{anyhow, bail, Result};
use std::path::Path;

const VIRTUAL_DIR: &str = "studio/";
const EXTENSION: &str = ".luau";

/// `studio/<instance path>.luau`, the plugin's `FilePaths` entry for a script.
pub fn virtual_path(instance_path: &str) -> String {
    format!("{VIRTUAL_DIR}{instance_path}{EXTENSION}")
}

fn unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/')
}

/// Percent-encodes a filesystem path for a `file://` URI; `/` stays.
pub fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if unreserved(byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Decodes `%XX` escapes; fails on a bad escape or non-UTF-8 result.
pub fn decode_path(encoded: &str) -> Result<String> {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = encoded
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or_else(|| anyhow!("bad URI escape in {encoded}"))?;
            out.push(hex);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| anyhow!("URI path is not UTF-8"))
}

/// The workspace root as a `file://` URI.
pub fn root_uri(root: &Path) -> String {
    format!("file://{}", encode_path(&root.to_string_lossy()))
}

/// The document URI of a script under `root`.
pub fn script_uri(root: &Path, instance_path: &str) -> String {
    format!(
        "file://{}/{}",
        encode_path(root.to_string_lossy().trim_end_matches('/')),
        encode_path(&virtual_path(instance_path))
    )
}

/// The instance path a document URI names, or None for a URI outside `root/studio/`.
pub fn instance_path_of(root: &Path, uri: &str) -> Option<String> {
    let encoded = uri.strip_prefix("file://")?;
    // Servers may encode a Windows drive or other characters differently; compare decoded paths.
    let decoded = decode_path(encoded).ok()?;
    let root = root.to_string_lossy();
    let rest = decoded.strip_prefix(root.trim_end_matches('/'))?;
    let rest = rest.strip_prefix('/')?.strip_prefix(VIRTUAL_DIR)?;
    let path = rest.strip_suffix(EXTENSION)?;
    (!path.is_empty()).then(|| path.to_string())
}

/// Validates an instance path given by a caller: `/`-joined, non-empty segments, escapes valid.
pub fn check_instance_path(path: &str) -> Result<()> {
    if path.is_empty() || path.split('/').any(str::is_empty) {
        bail!("bad-path: {path:?} is not an instance path such as ServerScriptService/Main")
    }
    if path.contains('.') && !path.contains('/') {
        bail!("bad-path: {path:?} uses dots; join instance names with `/`, such as ReplicatedStorage/Modules/Util")
    }
    for segment in path.split('/') {
        let bytes = segment.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                let ok = segment
                    .get(i + 1..i + 3)
                    .is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
                if !ok {
                    bail!("bad-path: {path:?} has a bad `%XX` escape; write `%25` for `%`")
                }
                i += 3;
            } else {
                i += 1;
            }
        }
    }
    Ok(())
}

/// An instance path as a caller wrote it. Every command that names Studio instances parses
/// with `parse_spec`: a JSON array of names, a `/`-joined escaped path, or a dot-joined path.
/// Dots cannot tell a separator from a dot inside a name, so a dot path resolves only against
/// known paths, and only when exactly one matches and none of its names holds a dot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathSpec {
    /// Escaped `/`-joined path from the service down.
    Exact(String),
    /// Dot-joined names, `game.` removed.
    Dotted(String),
}

/// Parses `--path`, `--instance`, `--parent`, `--driver` and the `lsp_*` path arguments.
pub fn parse_spec(input: &str) -> Result<PathSpec> {
    let text = input.trim();
    if text.starts_with('[') {
        let names: Vec<String> = serde_json::from_str(text).map_err(|_| {
            anyhow!("bad-path: {input:?} is not a JSON array of instance names")
        })?;
        if names.is_empty() || names.iter().any(String::is_empty) {
            bail!("bad-path: {input:?} needs nonempty instance names")
        }
        let path = names
            .iter()
            .map(|n| crate::studio_write::escape_segment(n))
            .collect::<Vec<_>>()
            .join("/");
        return Ok(PathSpec::Exact(path));
    }
    if text.contains('/') {
        let text = text.strip_prefix("game/").unwrap_or(text);
        check_instance_path(text)?;
        return Ok(PathSpec::Exact(text.to_string()));
    }
    let text = text.strip_prefix("game.").unwrap_or(text);
    if text.is_empty() || text.split('.').any(str::is_empty) {
        bail!("bad-path: {input:?} is not an instance path such as ServerScriptService/Main")
    }
    if text.contains('.') {
        return Ok(PathSpec::Dotted(text.to_string()));
    }
    check_instance_path(text)?;
    Ok(PathSpec::Exact(text.to_string()))
}

/// The raw instance names of a spec. A dot path splits at every dot.
pub fn spec_names(spec: &PathSpec) -> Vec<String> {
    match spec {
        PathSpec::Exact(path) => path
            .split('/')
            .map(|s| decode_path(s).unwrap_or_else(|_| s.to_string()))
            .collect(),
        PathSpec::Dotted(text) => text.split('.').map(str::to_string).collect(),
    }
}

/// Names of a container path for commands that resolve it inside Studio (`--parent`,
/// `--driver`): a JSON array, a `/` path, or a dot path split at every dot.
pub fn container_names(input: &str) -> Result<Vec<String>> {
    Ok(spec_names(&parse_spec(input)?))
}

/// Known paths whose names, joined with dots, equal `text`.
pub fn dotted_matches<'a>(text: &str, known: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    known
        .into_iter()
        .filter(|k| {
            k.split('/')
                .map(|s| decode_path(s).unwrap_or_else(|_| s.to_string()))
                .collect::<Vec<_>>()
                .join(".")
                == text
        })
        .collect()
}

/// The known path a spec names. Exact paths must be known; a dot path must match exactly one
/// known path, and with `strict` none of that path's names may hold a dot. Errors start
/// `not-found:`, `ambiguous:` or `bad-path:`.
pub fn resolve_with<'a>(
    spec: &PathSpec,
    known: impl IntoIterator<Item = &'a str>,
    strict: bool,
) -> Result<String> {
    match spec {
        PathSpec::Exact(path) => {
            if known.into_iter().any(|k| k == path) {
                Ok(path.clone())
            } else {
                bail!("not-found: no script at {path}")
            }
        }
        PathSpec::Dotted(text) => match dotted_matches(text, known).as_slice() {
            [] => bail!("not-found: no script matches {text}; join instance names with `/`, such as ServerScriptService/Main"),
            [one] if strict && one.split('/').any(|s| s.contains('.')) => bail!(
                "bad-path: {text} matches {one}, whose names contain dots; pass {one:?} or a JSON array of names"
            ),
            [one] => Ok(one.to_string()),
            many => bail!("ambiguous: {text} matches {}; pass one with `/`", many.join(", ")),
        },
    }
}

/// Whether `path` is `root` or stands below it.
pub fn under(path: &str, root: &str) -> bool {
    path == root || path.strip_prefix(root).is_some_and(|rest| rest.starts_with('/'))
}

/// `resolve_with` in strict form, for paths a caller typed.
pub fn resolve<'a>(spec: &PathSpec, known: impl IntoIterator<Item = &'a str>) -> Result<String> {
    resolve_with(spec, known, true)
}

/// `path` and its ancestors, for resolving scopes that may name a folder.
pub fn with_ancestors<'a>(paths: impl IntoIterator<Item = &'a str>) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for path in paths {
        let mut end = path.len();
        loop {
            out.insert(path[..end].to_string());
            match path[..end].rfind('/') {
                Some(i) => end = i,
                None => break,
            }
        }
    }
    out
}

/// LSP position (0-based line, UTF-16 offset) for a 1-based line and 1-based column counted in
/// Unicode characters. A column past the line end clamps to the end.
pub fn to_lsp(text: &str, line: usize, column: usize) -> Result<(u32, u32)> {
    if line == 0 || column == 0 {
        bail!("bad-position: line and column are 1-based")
    }
    let Some(content) = line_text(text, line - 1) else {
        bail!(
            "bad-position: line {line} is past the end ({} lines)",
            line_count(text)
        )
    };
    let utf16: usize = content.chars().take(column - 1).map(char::len_utf16).sum();
    Ok(((line - 1) as u32, utf16 as u32))
}

/// 1-based line and column (Unicode characters) for an LSP position.
pub fn from_lsp(text: &str, line: u32, character: u32) -> (usize, usize) {
    let content = line_text(text, line as usize).unwrap_or("");
    let mut units = 0u32;
    let mut column = 1;
    for c in content.chars() {
        if units >= character {
            break;
        }
        units += c.len_utf16() as u32;
        column += 1;
    }
    (line as usize + 1, column)
}

/// Byte offset in `text` of an LSP position, clamped to the line end.
pub fn byte_offset(text: &str, line: u32, character: u32) -> Result<usize> {
    let mut start = 0usize;
    for _ in 0..line {
        match text[start..].find('\n') {
            Some(n) => start += n + 1,
            None => bail!("edit-out-of-range: line {} is past the end", line + 1),
        }
    }
    let end = text[start..].find('\n').map_or(text.len(), |n| start + n);
    let content = text[start..end]
        .strip_suffix('\r')
        .unwrap_or(&text[start..end]);
    let mut units = 0u32;
    for (i, c) in content.char_indices() {
        if units >= character {
            return Ok(start + i);
        }
        units += c.len_utf16() as u32;
    }
    Ok(start + content.len())
}

/// The text of a 0-based line without its line ending.
pub fn line_text(text: &str, line: usize) -> Option<&str> {
    let mut lines = text.split('\n');
    let content = lines.nth(line)?;
    Some(content.strip_suffix('\r').unwrap_or(content))
}

/// Whitespace-collapsed text of a 0-based line: the line half of the key that matches a
/// finding with the same finding at the session baseline.
pub fn normalized_line(text: &str, line: usize) -> String {
    line_text(text, line)
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn line_count(text: &str) -> usize {
    text.split('\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn uris_round_trip_escaped_names() {
        let root = PathBuf::from("/private/var/T/harness lsp");
        let path = "ReplicatedStorage/A%2FB/Util Kit/é";
        let uri = script_uri(&root, path);
        assert_eq!(
            uri,
            "file:///private/var/T/harness%20lsp/studio/ReplicatedStorage/A%252FB/Util%20Kit/%C3%A9.luau"
        );
        assert_eq!(instance_path_of(&root, &uri).as_deref(), Some(path));
        assert_eq!(
            virtual_path(path),
            "studio/ReplicatedStorage/A%2FB/Util Kit/é.luau"
        );
        // A server that leaves safe characters unencoded still maps back.
        assert_eq!(
            instance_path_of(&root, "file:///private/var/T/harness%20lsp/studio/X/Y.luau")
                .as_deref(),
            Some("X/Y")
        );
        assert_eq!(instance_path_of(&root, "file:///other/studio/X.luau"), None);
        assert_eq!(
            instance_path_of(&root, "file:///private/var/T/harness%20lsp/warmup.luau"),
            None
        );
        assert_eq!(root_uri(&root), "file:///private/var/T/harness%20lsp");
    }

    #[test]
    fn instance_path_checks() {
        assert!(check_instance_path("ServerScriptService/Main").is_ok());
        assert!(check_instance_path("A/B%2FC").is_ok());
        assert!(check_instance_path("A//B").is_err());
        assert!(check_instance_path("").is_err());
        assert!(check_instance_path("A/100%").is_err());
        assert!(check_instance_path("ReplicatedStorage.Modules").is_err());
    }

    #[test]
    fn specs_parse_and_resolve_one_grammar() {
        let known = ["ServerScriptService/Tests/LIVE.X", "ServerScriptService/Main", "A/B%2FC"];
        let exact = parse_spec(r#"["ServerScriptService","Tests","LIVE.X"]"#).unwrap();
        assert_eq!(exact, PathSpec::Exact("ServerScriptService/Tests/LIVE.X".into()));
        assert_eq!(resolve(&exact, known).unwrap(), "ServerScriptService/Tests/LIVE.X");
        let dotted = parse_spec("game.ServerScriptService.Main").unwrap();
        assert_eq!(resolve(&dotted, known).unwrap(), "ServerScriptService/Main");
        let dotted_name = parse_spec("ServerScriptService.Tests.LIVE.X").unwrap();
        assert!(resolve(&dotted_name, known).unwrap_err().to_string().starts_with("bad-path:"));
        let nothing = parse_spec("ServerScriptService/Nothing").unwrap();
        assert!(resolve(&nothing, known).unwrap_err().to_string().starts_with("not-found:"));
        assert_eq!(spec_names(&parse_spec("A/B%2FC").unwrap()), vec!["A", "B/C"]);
        assert_eq!(container_names("game.ReplicatedStorage.Packages").unwrap(), vec!["ReplicatedStorage", "Packages"]);
        assert!(parse_spec("A..B").is_err());
        assert!(parse_spec("[]").is_err());
        assert!(with_ancestors(["A/B/C"]).contains("A/B"));
    }

    #[test]
    fn positions_convert_between_characters_and_utf16() {
        let text = "local a = 1\r\nlocal 😀b = \"é\"\nend";
        assert_eq!(to_lsp(text, 1, 1).unwrap(), (0, 0));
        // `b` is the 8th character of line 2; the emoji takes two UTF-16 units.
        assert_eq!(to_lsp(text, 2, 8).unwrap(), (1, 8));
        assert_eq!(from_lsp(text, 1, 8), (2, 8));
        // Past the end clamps.
        assert_eq!(to_lsp(text, 3, 99).unwrap(), (2, 3));
        assert!(to_lsp(text, 4, 1).is_err());
        assert!(to_lsp(text, 0, 1).is_err());
        assert_eq!(from_lsp(text, 0, 5), (1, 6));
        // Byte offsets skip CRLF and multibyte characters correctly.
        assert_eq!(byte_offset(text, 1, 8).unwrap(), text.find('b').unwrap());
        assert_eq!(byte_offset(text, 0, 99).unwrap(), text.find('\r').unwrap());
        assert_eq!(byte_offset(text, 2, 0).unwrap(), text.rfind("end").unwrap());
        assert!(byte_offset(text, 5, 0).is_err());
    }
}
