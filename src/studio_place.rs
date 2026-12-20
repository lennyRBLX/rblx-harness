//! `--place <Name>` on commands that take `--studio-id`: the AGENTS.md `## places` entry names
//! a PlaceId, and the one open Edit Studio holding that place supplies the id.
use anyhow::{anyhow, bail, Result};
use serde_json::Value;
use std::{ffi::OsString, path::Path};

/// Commands (family, first argument) that take `--studio-id`. Those marked `true` also read
/// `--place` themselves, so it stays in their arguments.
const STUDIO_ID_COMMANDS: &[(&str, &str, bool)] = &[
    ("types", "write", false),
    ("data-write", "", false),
    ("check", "studio", true),
    ("check", "style", false),
    ("packages", "push", false),
    ("studio", "source", false),
    ("studio", "output", false),
    ("studio", "artifact", false),
    ("studio", "census", false),
    ("studio", "session", false),
    ("studio", "wait", false),
    ("studio", "backup", false),
    ("studio", "checkpoint", false),
    ("studio", "models", false),
    ("studio", "attributes", false),
];

fn value_of(args: &[OsString], flag: &str) -> Option<(usize, String)> {
    args.iter().enumerate().find_map(|(i, a)| {
        let a = a.to_string_lossy();
        if a == flag {
            args.get(i + 1).map(|v| (i, v.to_string_lossy().into_owned()))
        } else {
            a.strip_prefix(&format!("{flag}="))
                .map(|v| (i, v.to_string()))
        }
    })
}

/// The id of the one open Studio in Edit whose PlaceId is `place_id`.
pub fn studio_for_place(studios: &[Value], name: &str, place_id: u64) -> Result<String> {
    let holding: Vec<&Value> = studios
        .iter()
        .filter(|s| s["place_id"].as_u64() == Some(place_id))
        .collect();
    let edit: Vec<&&Value> = holding
        .iter()
        .filter(|s| s["mode"].as_str().is_none_or(|m| m == "Edit"))
        .collect();
    match (edit.as_slice(), holding.len()) {
        ([one], _) => Ok(one["id"].as_str().unwrap_or_default().to_string()),
        ([], 0) => bail!("place-not-open: no open Studio holds {name} (PlaceId {place_id}); open it, then retry"),
        ([], _) => bail!("place-not-open: {name} is open only in a running test; stop it or pass --studio-id"),
        _ => bail!("ambiguous-studio: several Studios hold {name} (PlaceId {place_id}); pass --studio-id"),
    }
}

/// Replaces `--place <Name>` with `--studio-id <id>` on commands that take `--studio-id` and
/// have none. Other commands and arguments are left unchanged.
pub fn resolve(root: &Path, family: &str, args: &mut Vec<OsString>) -> Result<()> {
    let first = args.first().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(&(_, _, keeps_place)) = STUDIO_ID_COMMANDS
        .iter()
        .find(|(f, c, _)| *f == family && (c.is_empty() || *c == first))
    else {
        return Ok(());
    };
    if value_of(args, "--studio-id").is_some() || args.iter().any(|a| a == "--changed") {
        return Ok(());
    }
    let Some((index, name)) = value_of(args, "--place") else {
        return Ok(());
    };
    let places = crate::studio::read_places_block(&root.join("AGENTS.md"))?;
    let place_id = *places.get(&name).ok_or_else(|| {
        anyhow!(
            "unknown-place: {name} is not in the AGENTS.md places block; known: {}",
            places.keys().cloned().collect::<Vec<_>>().join(", ")
        )
    })?;
    let mcp_cmd = value_of(args, "--mcp-cmd").map(|(_, v)| v);
    let mut rpc = crate::studio_link::StudioRpc::new(mcp_cmd.as_deref(), 30)?;
    let id = studio_for_place(&rpc.list_studios()?, &name, place_id)?;
    if !keeps_place {
        let inline = args[index].to_string_lossy().starts_with("--place=");
        args.drain(index..if inline { index + 1 } else { index + 2 });
    }
    args.push(OsString::from("--studio-id"));
    args.push(OsString::from(id));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picks_the_one_edit_studio() {
        let studios = vec![
            json!({"id": "a", "place_id": 7, "mode": "Edit"}),
            json!({"id": "t", "place_id": 7, "mode": "Play"}),
            json!({"id": "b", "place_id": 8, "mode": "Edit"}),
        ];
        assert_eq!(studio_for_place(&studios, "Game", 7).unwrap(), "a");
        assert!(studio_for_place(&studios, "Lobby", 9).is_err());
    }
}
