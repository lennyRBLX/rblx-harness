#[path = "support/mcp.rs"]
mod mcp;

use serde_json::json;
use std::{fs, process::Command};

/// Run `checks` under Lute after the capture module and the fixture client.
fn run_capture(failure: &str, unreadable: bool, checks: &str) {
    let root = tempfile::tempdir().unwrap();
    let script = root.path().join("snapshot.luau");
    let capture = include_str!("../shared/test_support/MicroProfilerCapture.luau");
    let fixture = include_str!("fixtures/microprofiler-snapshot.luau");
    fs::write(
        &script,
        format!(
            "local failure, unreadable = {failure:?}, {unreadable}\n{fixture}\nlocal capture = (function()\n{capture}\nend)()\n{checks}"
        ),
    )
    .unwrap();
    let output = Command::new(rblx_harness::gates::bundled_tool("lute"))
        .arg("run")
        .arg(&script)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{failure}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn profile_snapshot_saves_package_exports_and_cleans_up() {
    let checks = r#"
local entry = capture.Stage("token")
capture.RunAsync(entry, "Edit", 0.5, 32)
if failure == "" then
	assert(entry.status == "complete", entry.error)
	assert(table.concat(calls, ",") == "new,capture,disable,viewer,html,destroy")
	local report = json.deserialize(entry.exports.report)
	assert(report.frames[1].frame_id == 100 and report.frames[1].absolute_frame_id == 200)
	assert(report.frames[1].end_ms == 16 and report.frames[1].gpu_partial)
	assert(report.worst_frames[1].frame_id == 101 and report.worst_frames[1].gpu_active_ms == 5)
	assert(#report.worst_frames == 2 and report.worst_frames[2].frame_id == 100)
	assert(#report.frames == 4 and report.frames[3].cpu_partial and report.frames[4].cpu_partial)
	assert(report.worst_frames[1].script_scopes[1].Name == "Script")
	assert(report.worst_frames[1].cpu_open_scopes == 2 and report.worst_frames[1].cpu_unmatched_exits == 1)
	assert(#report.memory_counters == 1 and report.memory_counters[1].name == "/memory/LuaHeap"
		and report.memory_counters[1].value_bytes == 50)
	local viewer = json.deserialize(entry.exports.viewer_data)
	assert(viewer.Harness.Frames[2].AbsoluteFrameId == 201 and viewer.Harness.Side == "Edit")
	assert(viewer.Harness.Memory[1].Samples[1].Value == 50)
	assert(entry.exports.html == "<!doctype html>")
else
	assert(entry.status == "failed" and entry.error:find(failure))
	assert(calls[3] == "disable" and calls[#calls] == "destroy")
	assert(not entry.exports)
end
capture.Release("token")
assert(capture.Get("token") == nil and entry.exports == nil)
"#;
    for failure in ["", "capture", "disable", "export"] {
        run_capture(failure, false, checks);
    }
}

#[test]
fn profile_snapshot_encodes_a_window_with_unreadable_names_and_samples() {
    let checks = r#"
local entry = capture.Stage("token")
capture.RunAsync(entry, "Server", 0.5, 32)
assert(entry.status == "complete", entry.error)
local report = json.deserialize(entry.exports.report)
assert(#report.frames == 4 and report.worst_frames[1].frame_id == 101)
local scope = report.worst_frames[1].script_scopes[2]
assert(scope.Name == "Timer #7" and scope.ScriptName == "Timer #7")
assert(data.Descriptors.Groups[1].Name == "Group #1")
assert(data.Descriptors.Threads[1].Name == "Thread #2")
assert(data.Counters.Counters[3].Name == "Counter #3")
assert(report.memory_counters[1].sample_count == 1 and report.memory_counters[1].value_bytes == 50)
"#;
    run_capture("", true, checks);
}

#[cfg(unix)]
#[test]
fn profile_snapshot_returns_a_short_summary_and_names_missing_coverage() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let (root, home) = (temp.path().join("project"), temp.path().join("home"));
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&home).unwrap();
    let exports = temp.path().join("exports.json");
    let launcher = temp.path().join("studio-mcp");
    fs::write(
        &launcher,
        format!(
            "#!/bin/sh\nexec /usr/bin/python3 '{}/tests/fixtures/profile_snapshot/fake_studio.py' '{}'\n",
            env!("CARGO_MANIFEST_DIR"),
            exports.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
    let launcher = launcher.to_string_lossy().into_owned();
    let envs = [
        ("ROBLOX_STUDIO_MCP", launcher.as_str()),
        ("RBLX_HARNESS_TESTING", "1"),
    ];

    let threads: Vec<_> = (2..18).collect();
    let snapshot = |full: usize| {
        // The slowest frames come first and have no events, as the buffer drops the oldest.
        let frames: Vec<_> = (0..64)
            .map(|index| {
                let partial = index < 64 - full;
                let (captured, missing) = if partial { (&[][..], &threads[..]) } else { (&threads[..], &[][..]) };
                json!({
                    "frame_id": index + 1, "absolute_frame_id": 901 + index,
                    "start_ms": index * 16, "end_ms": index * 16 + 80 - index, "cpu_ms": 80 - index,
                    "paused": false, "incomplete": false, "cpu_partial": partial, "gpu_partial": true,
                    "coverage": {
                        "ExpectedCpuThreadCount": 16, "CapturedCpuThreadCount": captured.len(),
                        "EventCoveragePercent": if partial { 0 } else { 100 }, "IsPartial": partial,
                        "CapturedCpuThreadIds": captured, "MissingCpuThreadIds": missing,
                        "ExpectedGpuThreadCount": 0, "CapturedGpuThreadCount": 0,
                        "GpuEventCoveragePercent": 0, "IsGpuPartial": false,
                        "CapturedGpuThreadIds": [], "MissingGpuThreadIds": [],
                        "HasCpuData": !partial, "HasGpuData": false,
                    },
                })
            })
            .collect();
        let scopes: Vec<_> = (0..8)
            .map(|index| {
                json!({
                    "Timeline": "CPU", "TimerId": index, "Name": format!("Script_Move{index}"),
                    "DisplayName": format!("Script: Move{index}"), "ScriptTimerId": index,
                    "ScriptName": format!("Move{index}"), "GroupId": 4, "GroupName": "Script",
                    "Color": 9079462, "InclusiveMilliseconds": 8.0 - index as f64,
                    "AverageCallMilliseconds": 0.5, "MaxCallMilliseconds": 1.25,
                    "PercentOfFrame": 12.5, "CallCount": 3, "ThreadIds": threads,
                })
            })
            .collect();
        let worst: Vec<_> = frames[64 - full..]
            .iter()
            .take(5)
            .map(|frame| {
                let mut frame = frame.clone();
                frame["cpu_scopes"] = json!(scopes);
                frame["gpu_scopes"] = json!([]);
                frame["script_scopes"] = json!(scopes);
                frame["cpu_open_scopes"] = json!(1);
                frame
            })
            .collect();
        let counters: Vec<_> = (0..192)
            .map(|index| {
                json!({
                    "name": format!("/memory/Luau/category{index}"), "frame_id": 64,
                    "absolute_frame_id": 964, "value_bytes": index * 1024,
                    "peak_bytes": index * 2048, "sample_count": 64,
                })
            })
            .collect();
        let report = json!({
            "schema": "roblox-microprofiler-frames-v2", "place_id": "123",
            "requested_duration_seconds": 0.5, "actual_duration_seconds": 0.53,
            "frames": frames, "worst_frames": worst, "memory_counters": counters,
        })
        .to_string();
        let viewer =
            json!({"Format": "RobloxMicroProfiler.InitData.v1", "Frames": vec![json!({}); 64]});
        fs::write(
            &exports,
            json!({"report": report, "viewer_data": viewer.to_string(), "html": "<!doctype html>"})
                .to_string(),
        )
        .unwrap();
        let result = mcp::call_env(
            &root,
            &home,
            &envs,
            "microprofiler_snapshot",
            json!({"studio_id": "fake", "datamodel": "Server"}),
        );
        assert_ne!(result["isError"], true, "{result}");
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(
            report.len() > 65_000 && text.len() < 12_000,
            "{} {}",
            report.len(),
            text.len()
        );
        let summary = result["structuredContent"].clone();
        let saved =
            |key: &str| fs::read_to_string(root.join(summary[key].as_str().unwrap())).unwrap();
        assert_eq!(saved("report_path"), report);
        assert_eq!(saved("viewer_data_path"), viewer.to_string());
        assert_eq!(saved("html_path"), "<!doctype html>");
        summary
    };

    let summary = snapshot(40);
    assert!(summary.get("coverage_warning").is_none(), "{summary}");
    assert_eq!(summary["frame_count"], 64);
    assert_eq!(summary["usable_timing_frames"], 64);
    assert_eq!(summary["event_coverage"]["cpu_full_frames"], 40);
    assert_eq!(summary["event_coverage"]["gpu_full_frames"], 0);
    assert_eq!(summary["frame_interval_ms"]["max"], 80.);
    assert_eq!(summary["slowest_frame"]["frame_id"], 1);
    assert_eq!(summary["slowest_frame"]["cpu_partial"], true);
    assert_eq!(summary["slowest_frame"]["cpu_event_coverage_percent"], 0);
    assert_eq!(summary["worst_frames"].as_array().unwrap().len(), 5);
    let worst = &summary["worst_frames"][0];
    assert_eq!(worst["frame_id"], 25);
    assert_eq!(worst["absolute_frame_id"], 925);
    assert_eq!(worst["cpu_ms"], 56);
    assert_eq!(worst["cpu_partial"], false);
    assert_eq!(worst["gpu_partial"], true);
    assert_eq!(worst["cpu_event_coverage_percent"], 100);
    assert_eq!(worst["cpu_open_scopes"], 1);
    assert_eq!(
        worst["script_scopes"][0],
        json!({"name": "Script_Move0", "script": "Move0", "inclusive_ms": 8.0, "calls": 3})
    );
    assert_eq!(summary["memory_counter_count"], 192);
    assert_eq!(summary["memory_counters"].as_array().unwrap().len(), 5);
    assert_eq!(summary["memory_counters"][0]["value_bytes"], 191 * 1024);

    let summary = snapshot(2);
    assert_eq!(summary["worst_frames"].as_array().unwrap().len(), 2);
    assert_eq!(summary["event_coverage"]["cpu_full_frames"], 2);
    let warning = summary["coverage_warning"].as_str().unwrap();
    assert!(warning.contains("2 of 64 frames"), "{warning}");
}
