//! Source digests that Studio and the harness compute alike, and the freshness of recorded
//! digests against live Studio. `Codec.digest` in the harness test support is the Luau twin.
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) const DIGEST_TAG: &str = "fnv1a32:";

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
    format!("{DIGEST_TAG}{hash:08x}:{length}")
}

/// Whether text has the shape `digest` returns.
pub fn valid_digest(text: &str) -> bool {
    text.strip_prefix(DIGEST_TAG).is_some_and(valid_digest_body)
}

pub(crate) fn valid_digest_body(text: &str) -> bool {
    let mut parts = text.split(':');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(hex), Some(len), None)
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

/// Compare recorded `(instance path, digest)` pairs with the scripts of the place `rpc` targets, read as digests in one call
/// per 128 paths; no script text leaves Studio. Status is `current`, `stale`, `unresolved` (no
/// script at the path) or `unrecorded`. Stale entries list the `digest` of each script at the
/// instance path under `studio`.
pub fn studio_freshness(
    rpc: &mut crate::studio_link::StudioRpc,
    recorded: &[(String, String)],
) -> Result<Value> {
    freshness(recorded, |paths| rpc.read_digests(paths))
}

/// `studio_freshness` for a run that loaded editor text: it compares with the text each script's
/// editor shows now, so committing the same drafts keeps the run current.
pub fn editor_freshness(
    rpc: &mut crate::studio_link::StudioRpc,
    recorded: &[(String, String)],
) -> Result<Value> {
    freshness(recorded, |paths| rpc.read_editor_digests(paths))
}

fn freshness(
    recorded: &[(String, String)],
    read: impl FnOnce(&[String]) -> Result<BTreeMap<String, Vec<String>>>,
) -> Result<Value> {
    if recorded.is_empty() {
        return Ok(unrecorded("studio"));
    }
    let paths: Vec<String> = recorded.iter().map(|(p, _)| p.clone()).collect();
    let current = read(&paths)?
        .into_iter()
        .filter(|(_, digests)| !digests.is_empty())
        .map(|(path, digests)| {
            let found = digests.into_iter().map(|d| json!({"digest": d})).collect();
            (path, found)
        })
        .collect();
    Ok(compare("studio", recorded, &current))
}

/// The report for a run that recorded no digests, which no source can call current.
pub fn unrecorded(source: &str) -> Value {
    compare(source, &[], &BTreeMap::new())
}

/// The freshness report for `recorded` given each resolved instance path's current entries,
/// each carrying a `digest`; `source` names where the entries came from.
fn compare(
    source: &str,
    recorded: &[(String, String)],
    current: &BTreeMap<String, Vec<Value>>,
) -> Value {
    let mut stale = Vec::new();
    let mut unresolved = Vec::new();
    for (instance, expected) in recorded {
        let Some(found) = current.get(instance) else {
            unresolved.push(json!(instance));
            continue;
        };
        if !found
            .iter()
            .any(|entry| entry["digest"] == expected.as_str())
        {
            stale.push(json!({"instance": instance, "recorded": expected, source: found}));
        }
    }
    let status = if recorded.is_empty() {
        "unrecorded"
    } else if !stale.is_empty() {
        "stale"
    } else if !unresolved.is_empty() {
        "unresolved"
    } else {
        "current"
    };
    json!({
        "status": status,
        "source": source,
        "checked": recorded.len(),
        "stale": stale,
        "unresolved": unresolved,
    })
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
