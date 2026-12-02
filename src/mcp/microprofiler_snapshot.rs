use crate::studio::StudioRpc;
use anyhow::{ensure, Context, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

const SAMPLER: &str = include_str!("../../tools/profile/microprofiler_snapshot.luau");

#[derive(Deserialize, JsonSchema)]
enum Datamodel {
    Edit,
    Client,
    Server,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    /// Studio instance ID from the Studio connector.
    #[schemars(length(min = 1, max = 256))]
    studio_id: String,
    /// Existing Studio datamodel from which to read the profiler.
    datamodel: Datamodel,
    /// Maximum recent frames to return, from 1 to 32. Defaults to 8.
    #[schemars(range(min = 1, max = 32))]
    frames: Option<u8>,
}

pub(super) fn capture(input: Snapshot) -> Result<Value> {
    capture_with(input, |id, datamodel, code| {
        StudioRpc::new(None, 20)?.call(
            "execute_luau",
            json!({"code": code, "datamodel_type": datamodel}),
            Some(id),
        )
    })
}

fn capture_with(
    input: Snapshot,
    execute: impl FnOnce(&str, &str, &str) -> Result<String>,
) -> Result<Value> {
    ensure!(
        !input.studio_id.trim().is_empty() && input.studio_id.len() <= 256,
        "supply a Studio instance ID"
    );
    let count = input.frames.unwrap_or(8);
    ensure!((1..=32).contains(&count), "frames must be 1 to 32");
    let datamodel = match input.datamodel {
        Datamodel::Edit => "Edit",
        Datamodel::Client => "Client",
        Datamodel::Server => "Server",
    };
    let code = format!("local capture = (function()\n{SAMPLER}\nend)()\nreturn capture({count})");
    let text = execute(&input.studio_id, datamodel, &code)?;
    let mut data: Value = serde_json::from_str(text.trim())
        .context("Studio did not return the MicroProfiler snapshot as JSON")?;
    let available = data["available_frames"]
        .as_u64()
        .context("Studio did not report the available MicroProfiler frame count")?;
    if available == 0 && data["frames"].is_null() {
        data["frames"] = json!([]);
    }
    ensure!(
        data["frames"]
            .as_array()
            .is_some_and(|rows| rows.len() as u64 == available.min(u64::from(count))),
        "Studio returned an incomplete MicroProfiler snapshot"
    );
    data["datamodel"] = json!(datamodel);
    data["studio_id"] = json!(input.studio_id);
    data["schema"] = json!("roblox-microprofiler-frames-v1");
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn microprofiler_snapshot_reads_only_recent_frames_and_disposes_the_session() {
        let temp = tempfile::tempdir().unwrap();
        let script = temp.path().join("capture.luau");
        let fixture = include_str!("../../tests/fixtures/microprofiler-snapshot.luau");
        let lute = crate::toolchain::pinned_tool("lute").unwrap();
        for (target, available, requested, broken) in [
            ("Edit", 40, 8, false),
            ("Server", 1, 32, false),
            ("Client", 0, 1, false),
            ("Edit", 1, 1, true),
        ] {
            let input = serde_json::from_value(json!({
                "studio_id":"selected", "datamodel":target, "frames":requested,
            }))
            .unwrap();
            let report = capture_with(input, |id, datamodel, code| {
                assert_eq!((id, datamodel), ("selected", target));
                let check = r#"
assert(copies == 1 and opens == 1 and disposals == 1)
assert(reads == math.min(requested, available))
if not ok then error(result) end
print(result)
"#;
                fs::write(&script, format!("local available, requested, broken = {available}, {requested}, {broken}\n{fixture}\nlocal ok, result = pcall(function()\n{code}\nend)\n{check}"))?;
                let output = Command::new(&lute).arg("run").arg(&script).output()?;
                ensure!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                Ok(String::from_utf8(output.stdout)?)
            });
            if broken {
                assert!(report
                    .unwrap_err()
                    .to_string()
                    .contains("Invalid MicroProfiler CPU frame interval"));
                continue;
            }
            let report = report.unwrap();
            assert_eq!(report["datamodel"], target);
            assert_eq!(report["available_frames"], available);
            assert_eq!(
                report["frames"].as_array().unwrap().len(),
                requested.min(available) as usize
            );
            if available == 40 {
                assert_eq!(
                    report["frames"][0],
                    json!({"frame_id":42,"absolute_frame_id":442,"cpu_ms":42,"paused":false,"incomplete":false})
                );
                assert_eq!(report["frames"][5]["paused"], true);
                assert_eq!(report["frames"][7]["absolute_frame_id"], 549);
                assert_eq!(report["frames"][7]["incomplete"], true);
            }
        }
    }
}
