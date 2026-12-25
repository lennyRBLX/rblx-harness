use crate::{
    profile::frame_mcp::{self, summary},
    studio::StudioRpc,
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    path::Path,
    thread,
    time::{Duration, Instant},
};

const CAPTURE: &str = include_str!("../../shared/test_support/MicroProfilerCapture.luau");
const TRANSPORT: &str = include_str!("../../tools/profile/microprofiler_snapshot.luau");
const OUTPUT: &str = ".harness/captures";
const MAX_BYTES: usize = 128 * 1024 * 1024;
const CHUNK_BYTES: usize = 64 * 1024;

#[derive(Deserialize, JsonSchema, PartialEq)]
enum Datamodel {
    Edit,
    Client,
    Server,
}

impl Datamodel {
    fn name(&self) -> &'static str {
        match self {
            Self::Edit => "Edit",
            Self::Client => "Client",
            Self::Server => "Server",
        }
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    /// Studio instance ID from the Studio MCP's studio list.
    #[schemars(length(min = 1, max = 256))]
    studio_id: String,
    /// Open datamodel to capture in: Edit, or a playtest's Client or Server.
    datamodel: Datamodel,
    /// Frame limit, 1 to 256. Default 32.
    #[schemars(range(min = 1, max = 256))]
    frames: Option<u16>,
    /// Capture window in seconds, 0.05 to 5. Default 0.5.
    #[schemars(range(min = 0.05, max = 5.0))]
    duration_seconds: Option<f64>,
    /// To save a test runner's window: 1 to 32 exact instance names from the DataModel down to
    /// the running driver, such as ["ServerScriptService", "Tests", "Runner"]. Not in Edit.
    #[schemars(length(min = 1, max = 32))]
    runner_path: Option<Vec<String>>,
    /// The driver's RunId. Required with runner_path.
    #[schemars(length(min = 1, max = 256))]
    run_id: Option<String>,
}

pub(super) fn capture(root: &Path, input: Snapshot) -> Result<Value> {
    let mut connection = None;
    capture_with(root, input, |id, side, request| {
        let rpc = match &mut connection {
            Some(rpc) => rpc,
            None => connection.insert(StudioRpc::new(None, 20)?),
        };
        let request_json = serde_json::to_string(&request)?;
        let mut delimiter = String::from("==");
        while request_json.contains(&format!("]{delimiter}]")) {
            delimiter.push('=');
        }
        let code = format!(
            "local capture = (function()\n{CAPTURE}\nend)()\nlocal handle = (function()\n{TRANSPORT}\nend)()\nreturn handle(capture, game:GetService(\"HttpService\"):JSONDecode([{delimiter}[{request_json}]{delimiter}]))"
        );
        rpc.call(
            "execute_luau",
            json!({"code": code, "datamodel_type": side}),
            Some(id),
        )
    })
}

fn capture_with(
    root: &Path,
    input: Snapshot,
    mut call: impl FnMut(&str, &str, Value) -> Result<String>,
) -> Result<Value> {
    ensure!(
        !input.studio_id.trim().is_empty() && input.studio_id.len() <= 256,
        "supply a Studio instance ID"
    );
    let frames = input.frames.unwrap_or(32);
    let duration = input.duration_seconds.unwrap_or(0.5);
    ensure!((1..=256).contains(&frames), "frames must be 1 to 256");
    ensure!(
        (0.05..=5.).contains(&duration),
        "duration_seconds must be 0.05 to 5"
    );
    ensure!(
        input.runner_path.is_some() == input.run_id.is_some(),
        "runner_path and run_id must be supplied together"
    );
    if let Some(path) = &input.runner_path {
        ensure!(
            input.datamodel != Datamodel::Edit
                && (1..=32).contains(&path.len())
                && path
                    .iter()
                    .all(|name| !name.is_empty() && name.len() <= 256)
                && input
                    .run_id
                    .as_ref()
                    .is_some_and(|id| !id.is_empty() && id.len() <= 256),
            "runner capture requires a Client or Server driver path and run ID"
        );
        ensure!(
            input.frames.is_none() && input.duration_seconds.is_none(),
            "runner capture bounds come from the test spec"
        );
    }

    let locks = crate::gates::cache().join("microprofiler");
    fs::create_dir_all(&locks)?;
    use sha2::{Digest, Sha256};
    let studio_key = hex::encode(Sha256::digest(input.studio_id.as_bytes()));
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(locks.join(studio_key))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .context("another tool call is collecting a MicroProfiler capture in this Studio")?;

    let side = input.datamodel.name();
    let token = uuid::Uuid::new_v4().simple().to_string();
    let request = json!({
        "token": token,
        "side": side,
        "seconds": duration,
        "frames": frames,
        "runner_path": input.runner_path,
        "run_id": input.run_id,
    });
    let mut execute = |action: &str, read: Option<(&str, usize, usize)>| -> Result<String> {
        let mut args = request.clone();
        args["action"] = json!(action);
        if let Some((kind, first, last)) = read {
            args["kind"] = json!(kind);
            args["first"] = json!(first);
            args["last"] = json!(last);
        }
        call(&input.studio_id, side, args)
    };
    if input.runner_path.is_none() {
        ensure!(
            execute("start", None)?.trim() == "started",
            "Studio did not start the capture"
        );
    }
    let status = wait_for_capture(|| execute("status", None))?;
    let mut read = |kind| {
        let bytes = status["sizes"][kind]
            .as_u64()
            .and_then(|size| usize::try_from(size).ok())
            .context("Studio did not return the export size")?;
        read_export(bytes, |first, last| {
            execute("read", Some((kind, first, last)))
        })
    };

    let report_data = read("report")?;
    let report: Value = serde_json::from_slice(&report_data)
        .context("Studio did not return a MicroProfiler report")?;
    ensure!(
        report["schema"] == "roblox-microprofiler-frames-v2"
            && report["frames"]
                .as_array()
                .is_some_and(|frames| (1..=256).contains(&frames.len())),
        "Studio returned an incomplete MicroProfiler report"
    );
    let mut result = summary::summarize(&report)?;
    let directory = capture_directory(root)?;
    let viewer_data = read("viewer_data")?;
    let viewer: Value =
        serde_json::from_slice(&viewer_data).context("Invalid viewer data export")?;
    ensure!(
        viewer["Format"] == "RobloxMicroProfiler.InitData.v1"
            && viewer["Frames"].as_array().map(Vec::len)
                == report["frames"].as_array().map(Vec::len),
        "Studio returned incomplete viewer data"
    );
    fs::write(directory.path().join("viewer-data.json"), viewer_data)?;
    let html = read("html")?;
    ensure!(
        html.starts_with(b"<!doctype html>"),
        "Invalid MicroProfiler HTML export"
    );
    fs::write(directory.path().join("capture.html"), html)?;
    fs::write(directory.path().join("report.json"), report_data)?;
    let saved = directory.keep();
    for (key, name) in [
        ("viewer_data_path", "viewer-data.json"),
        ("html_path", "capture.html"),
        ("report_path", "report.json"),
    ] {
        result[key] = json!(crate::relative_source_path(root, &saved.join(name))?);
    }
    let mut blocks = frame_mcp::blocks(viewer);
    for key in ["physics", "fast_clusters"] {
        result[key] = blocks[key].take();
    }
    result["datamodel"] = json!(side);
    result["studio_id"] = json!(input.studio_id);
    let released = execute("release", None).and_then(|reply| {
        ensure!(
            reply.trim() == "released",
            "Studio did not release the staged capture"
        );
        Ok(())
    });
    if let Err(error) = released {
        result["release_warning"] = json!(error.to_string());
    }
    Ok(result)
}

fn wait_for_capture(mut status: impl FnMut() -> Result<String>) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let result: Value = serde_json::from_str(status()?.trim())
            .context("Studio did not return a MicroProfiler capture status")?;
        match result["status"].as_str() {
            Some("complete") => return Ok(result),
            Some("failed") => bail!(
                "{}",
                result["error"]
                    .as_str()
                    .unwrap_or("MicroProfiler capture failed")
            ),
            Some("pending" | "recording" | "exporting") => (),
            _ => bail!("Studio returned an unknown MicroProfiler capture status"),
        }
        ensure!(
            Instant::now() < deadline,
            "MicroProfiler capture is still pending"
        );
        thread::sleep(Duration::from_millis(150));
    }
}

fn read_export(
    bytes: usize,
    mut chunk: impl FnMut(usize, usize) -> Result<String>,
) -> Result<Vec<u8>> {
    ensure!(
        bytes > 0 && bytes <= MAX_BYTES.div_ceil(3) * 4 && bytes % 4 == 0,
        "invalid MicroProfiler export size"
    );
    let mut data = Vec::with_capacity(bytes / 4 * 3);
    for start in (0..bytes).step_by(CHUNK_BYTES) {
        let end = (start + CHUNK_BYTES).min(bytes);
        let part = chunk(start + 1, end)?;
        let part = part.trim();
        ensure!(
            part.len() == end - start,
            "Studio cut short a MicroProfiler export chunk"
        );
        STANDARD
            .decode_vec(part, &mut data)
            .context("Invalid MicroProfiler export chunk")?;
    }
    ensure!(
        data.len() <= MAX_BYTES,
        "MicroProfiler export exceeds 128 MiB"
    );
    Ok(data)
}

fn capture_directory(root: &Path) -> Result<tempfile::TempDir> {
    let project = cap_std::fs::Dir::open_ambient_dir(root, cap_std::ambient_authority())?;
    project.create_dir_all(OUTPUT)?;
    let output = root.join(OUTPUT).canonicalize()?;
    ensure!(
        output.starts_with(root),
        "capture directory resolves outside the project"
    );
    let directory = tempfile::Builder::new()
        .prefix("capture-")
        .tempdir_in(output)?;
    Ok(directory)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::frame_mcp::{self, physics::fixture};

    #[test]
    fn physics_split_matches_profile_frames_on_the_saved_capture() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let rebuild = [
            (1, "updateInvalidatedFastClusters", 9., 10.),
            (1, "FastCluster::updateGeometry", 9.25, 9.75),
            (1, "FastCluster::finalizeSkinningAndEntities", 9.5, 9.625),
        ];
        let viewer = fixture::viewer(&[0., 4., 16.], &[fixture::STEP, &rebuild].concat());
        let frames: Vec<_> = viewer["Frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|frame| {
                let interval =
                    frame["FrameEnd"].as_f64().unwrap() - frame["FrameStart"].as_f64().unwrap();
                json!({
                    "frame_id": frame["Id"], "cpu_ms": interval, "paused": false,
                    "incomplete": false, "cpu_partial": false, "gpu_partial": false,
                })
            })
            .collect();
        let report = json!({
            "schema": "roblox-microprofiler-frames-v2", "frames": frames,
            "worst_frames": [], "memory_counters": [],
        });
        let exports = json!({
            "report": STANDARD.encode(report.to_string()),
            "viewer_data": STANDARD.encode(viewer.to_string()),
            "html": STANDARD.encode("<!doctype html>"),
        });
        let input = serde_json::from_value(json!({
            "studio_id": format!("test-{}", uuid::Uuid::new_v4()), "datamodel": "Server",
        }))
        .unwrap();
        let snapshot = capture_with(&root, input, |_, side, request| {
            assert_eq!(side, "Server");
            Ok(match request["action"].as_str().unwrap() {
                "start" => "started".into(),
                "status" => json!({"status": "complete", "sizes": {
                    "report": exports["report"].as_str().unwrap().len(),
                    "viewer_data": exports["viewer_data"].as_str().unwrap().len(),
                    "html": exports["html"].as_str().unwrap().len(),
                }})
                .to_string(),
                "read" => {
                    let bound = |key: &str| request[key].as_u64().unwrap() as usize;
                    let text = exports[request["kind"].as_str().unwrap()].as_str().unwrap();
                    text[bound("first") - 1..bound("last")].to_owned()
                }
                "release" => "released".into(),
                action => panic!("{action}"),
            })
        })
        .unwrap();
        let args = json!({"path": snapshot["viewer_data_path"]});
        let saved = frame_mcp::frames(&root, &serde_json::from_value(args).unwrap()).unwrap();
        assert_eq!(snapshot["physics"]["status"], "available", "{snapshot}");
        assert_eq!(snapshot["physics"], saved["physics"]);
        assert_eq!(
            snapshot["fast_clusters"]["verdict"], "1 full geometry rebuild",
            "{snapshot}"
        );
        assert_eq!(
            snapshot["fast_clusters"].to_string(),
            saved["fast_clusters"].to_string()
        );
    }
}
