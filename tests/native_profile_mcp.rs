#[path = "support/mcp.rs"]
mod mcp;

use serde_json::json;
use std::fs;

#[test]
fn profile_mcp_distinguishes_frame_time_scope_time_and_sampled_cpu() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("frames.json"),
        include_bytes!("fixtures/microprofiler-viewer-data.json"),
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
    assert_eq!(report["spikes"][0]["frame_id"], 2);
    assert_eq!(report["spikes"][0]["absolute_frame_id"], 901);
    assert_eq!(report["spikes"][0]["cpu_partial"], false);
    assert_eq!(report["gpu_markers"][0]["name"], "Draw");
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
    let memory = mcp::call(root, root, "profile_memory", json!({"path":"frames.json"}));
    let report = &memory["structuredContent"];
    assert_eq!(report["counter_count"], 1, "{memory}");
    assert_eq!(report["counters"][0]["name"], "/memory/Luau/heap");
    assert_eq!(report["counters"][0]["peak_bytes"], 323);
    assert_eq!(report["counters"][0]["value_bytes"], 309);

    let flamegraph = mcp::call(
        root,
        root,
        "profile_flamegraph",
        json!({"path":"frames.json", "format":"microprofiler"}),
    );
    assert_eq!(
        flamegraph["structuredContent"]["completed_scope_count"], 3,
        "{flamegraph}"
    );
    assert_eq!(flamegraph["content"][1]["mimeType"], "image/png");

    let scopes = mcp::call(
        root,
        root,
        "microprofiler_scopes",
        json!({"scopes":["worldStep","CustomTimer"]}),
    );
    assert_eq!(
        scopes["structuredContent"]["scopes"][0]["category"], "Physics Group",
        "{scopes}"
    );
    assert_eq!(scopes["structuredContent"]["scopes"][1]["known"], false);

    fs::write(
        root.join("legacy.json"),
        include_bytes!("fixtures/profiler-window.json"),
    )
    .unwrap();
    let legacy = mcp::call(root, root, "profile_frames", json!({"path":"legacy.json"}));
    assert_eq!(legacy["isError"], true, "{legacy}");

    let cpu = mcp::call(root, root, "script_hotspots", json!({"path": "cpu.json"}));
    let report = &cpu["structuredContent"];
    assert_eq!(report["total_cpu_us"], 1500, "{cpu}");
    assert_eq!(report["session_duration_ms"], 10);
    assert_eq!(report["hotspots"][0]["self_us"], 750);
}
