use super::Side;
use crate::studio::StudioRpc;
use anyhow::{ensure, Context, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

const SAMPLER: &str = include_str!("../../tools/profile/studio_stats.luau");

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Sample {
    /// Studio instance ID from the Studio MCP's studio list.
    #[schemars(length(min = 1, max = 256))]
    studio_id: String,
    /// Side of the running playtest to sample.
    side: Side,
    /// Snapshots to take, 1 to 10. Default 3.
    #[schemars(range(min = 1, max = 10))]
    samples: Option<u8>,
    /// Wait between snapshots in milliseconds, 100 to 1000. Default 250.
    #[schemars(range(min = 100, max = 1000))]
    interval_ms: Option<u16>,
}

pub(super) fn sample(input: Sample) -> Result<Value> {
    sample_with(input, |id, datamodel, code| {
        StudioRpc::new(None, 20)?.call(
            "execute_luau",
            json!({"code": code, "datamodel_type": datamodel}),
            Some(id),
        )
    })
}

fn sample_with(
    input: Sample,
    execute: impl FnOnce(&str, &str, &str) -> Result<String>,
) -> Result<Value> {
    let count = input.samples.unwrap_or(3);
    let interval = input.interval_ms.unwrap_or(250);
    ensure!(
        !input.studio_id.trim().is_empty() && input.studio_id.len() <= 256,
        "supply a Studio instance ID"
    );
    ensure!((1..=10).contains(&count), "samples must be 1 to 10");
    ensure!(
        (100..=1000).contains(&interval),
        "interval_ms must be 100 to 1000"
    );
    let (side, datamodel) = match input.side {
        Side::Server => ("SERVER", "Server"),
        Side::Client => ("CLIENT", "Client"),
    };
    let code = format!("local sample = (function()\n{SAMPLER}\nend)()\nreturn sample(game, \"{side}\", {count}, {interval})");
    let text = execute(&input.studio_id, datamodel, &code)?;
    let capture: Value = serde_json::from_str(text.trim())
        .context("Studio did not return the Stats capture as JSON")?;
    ensure!(
        capture["schema"] == "roblox-stats-memory-v1"
            && capture["side"] == side
            && capture["samples"]
                .as_array()
                .is_some_and(|rows| rows.len() == usize::from(count)),
        "Studio returned an incomplete Stats capture"
    );
    Ok(capture)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn stats_sampler_targets_the_selected_side_and_preserves_untracked_memory() {
        let temp = tempfile::tempdir().unwrap();
        let script = temp.path().join("stats.luau");
        let mock = include_str!("../../tests/fixtures/studio-stats.luau");
        for (side, expected, tracking) in [("CLIENT", "Client", true), ("SERVER", "Server", false)]
        {
            let input = serde_json::from_value(json!({
                "studio_id": "selected", "side": side, "samples": 2, "interval_ms": 100,
            }))
            .unwrap();
            let report = sample_with(input, |id, selected, code| {
                assert_eq!((id, selected), ("selected", expected));
                fs::write(
                    &script,
                    format!(
                        "local isClient = {tracking}\n{mock}\nprint((function()\n{code}\nend)())"
                    ),
                )?;
                let output = Command::new(crate::toolchain::pinned_tool("lute")?)
                    .arg("run")
                    .arg(&script)
                    .output()?;
                ensure!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(String::from_utf8(output.stdout)?)
            })
            .unwrap();
            let row = &report["samples"][1];
            assert_eq!(report["place_id"], "42");
            assert_eq!(row["total_mb"], 125);
            assert_eq!(row["instance_count"], 15);
            assert_eq!(row["physics_step_with_scripts_ms"], 3);
            if tracking {
                assert_eq!(row["tags_mb"]["LuaHeap"], 7);
                assert_eq!(row["frame_ms"], 18);
            } else {
                assert!(row.get("tags_mb").is_none());
                assert_eq!(row["heartbeat_ms"], 11);
            }
        }
    }
}
