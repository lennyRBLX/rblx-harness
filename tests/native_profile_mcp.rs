#[path = "support/mcp.rs"]
mod mcp;

use serde_json::json;
use std::fs;

#[test]
fn profiling_mcp_distinguishes_frame_time_scope_time_and_sampled_cpu() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("frames.json"),
        include_bytes!("fixtures/profiler-window.json"),
    )
    .unwrap();
    fs::write(
        root.join("cpu.json"),
        include_bytes!("fixtures/script-profiler-v2.json"),
    )
    .unwrap();
    let frames = mcp::call(
        root,
        root,
        "profile_frames",
        json!({
            "path": "frames.json", "marker": "Spatial/B08/box", "place": "87497640614278",
            "minimum_frames": 3, "spike_ms": 17,
        }),
    );
    let report = &frames["structuredContent"];
    assert_eq!(report["spike_count"], 1, "{frames}");
    assert_eq!(report["window"]["frames"], 3);
    let scope_ms = report["window"]["scope_max_ms"].as_f64().unwrap();
    assert!((0.40..0.41).contains(&scope_ms));
    assert!(report["frame_interval_ms"]["max"].as_f64().unwrap() > 17.);

    let incomplete = mcp::call(
        root,
        root,
        "profile_frames",
        json!({
            "path": "frames.json", "marker": "Spatial/B08/box", "expected_frames": 3
        }),
    );
    assert_eq!(incomplete["isError"], true, "{incomplete}");
    let cpu = mcp::call(root, root, "script_hotspots", json!({"path": "cpu.json"}));
    let report = &cpu["structuredContent"];
    assert_eq!(report["total_cpu_us"], 1500, "{cpu}");
    assert_eq!(report["session_duration_ms"], 10);
    assert_eq!(report["hotspots"][0]["self_us"], 750);
}
