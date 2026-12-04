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
