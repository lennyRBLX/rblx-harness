#[path = "support/mcp.rs"]
mod mcp;

use serde_json::{json, Value};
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
    assert_eq!(report["physics"]["status"], "unavailable", "{frames}");
    assert_eq!(
        report["physics"]["missing_scopes"][0],
        "physicsSteppedTotal"
    );
    let scope_ms = report["window"]["scope_max_ms"].as_f64().unwrap();
    assert!((0.40..0.41).contains(&scope_ms));
    assert!(report["frame_interval_ms"]["max"].as_f64().unwrap() > 17.);

    // Scopes read their per-frame cost in one call, and frame rows come on request.
    assert!(report["frames"].is_null() && report["scopes"].is_null(), "{frames}");
    let scopes = mcp::call(
        root,
        root,
        "profile_frames",
        json!({"path": "frames.json", "scopes": ["Spatial/", "Missing"], "frame_rows": true}),
    );
    let report = &scopes["structuredContent"];
    assert_eq!(report["frames"].as_array().unwrap().len(), 3, "{scopes}");
    let row = &report["scopes"][0];
    assert_eq!((&row["frames"], &row["calls"]), (&json!(3), &json!(3)), "{scopes}");
    assert_eq!(row["frame_ms"]["max"], row["max_call_ms"], "{scopes}");
    assert!(row["worst_frame"]["frame_id"].is_u64(), "{scopes}");
    assert_eq!((&report["scopes"][1]["frames"], &report["scopes"][1]["frame_ms"]), (&json!(0), &Value::Null));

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
    assert!(scopes["structuredContent"].get("matches").is_none());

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

/// Two measured frames and a partial one lie before the marker window, which holds a pass that
/// rebuilt on the worker and a pass on Main that did not while the worker entered a rebuild. The
/// partial frame opens a pass whose exit lands in the next frame.
#[test]
fn profile_frames_count_fastcluster_work_in_a_marker_window() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(
        root.join("frames.json"),
        include_bytes!("fixtures/microprofiler-fast-clusters.json"),
    )
    .unwrap();
    let report = mcp::call(
        root,
        root,
        "profile_frames",
        json!({"path": "frames.json", "marker": "Rig/Resize"}),
    );
    let expected = json!({
        "status": "available",
        "unit": "ms",
        "metric": "Scope entries and inclusive milliseconds on CPU threads in the measured frames. calls counts entries; total_ms and worst_ms come from calls that closed in a measured frame. A geometry pass is one FastCluster::updateGeometry call; rebuilt is true when FastCluster::finalizeSkinningAndEntities entered on its thread since that thread's previous pass. control counts the frames before the marker window; when it is not quiet, the window holds work the marker did not cause. Saved captures hold no scope labels, so a pass does not name its cluster.",
        "verdict": "2 full geometry rebuilds",
        "frames": 2,
        "skipped_frames": 0,
        "scopes": [
            {"key": "entity", "scope": "FastCluster::updateEntity", "registered": true, "calls": 2, "total_ms": 1.5, "worst_ms": 1.0},
            {"key": "instance", "scope": "updateInstanceData", "registered": true, "calls": 1, "total_ms": 0.05, "worst_ms": 0.05},
            {"key": "materials", "scope": "updateCompositeTextureMaterials", "registered": false, "calls": 0, "total_ms": 0.0, "worst_ms": 0.0},
            {"key": "geometry", "scope": "FastCluster::updateGeometry", "registered": true, "calls": 2, "total_ms": 0.946, "worst_ms": 0.7},
            {"key": "rebuild", "scope": "FastCluster::finalizeSkinningAndEntities", "registered": true, "calls": 2, "total_ms": 0.6, "worst_ms": 0.5},
            {"key": "finish", "scope": "FastCluster::finishUpdatingGeometry", "registered": true, "calls": 1, "total_ms": 0.025, "worst_ms": 0.025},
            {"key": "prepare", "scope": "updateInvalidatedFastClusters", "registered": true, "calls": 2, "total_ms": 1.95, "worst_ms": 1.25},
            {"key": "instanced", "scope": "updateInstancedClusters2", "registered": true, "calls": 0, "total_ms": 0.0, "worst_ms": 0.0},
        ],
        "worst_frame": {"index": 3, "frame_id": 43, "absolute_frame_id": 903, "prepare_ms": 1.25},
        "geometry_pass_count": 2,
        "geometry_passes": [
            {"index": 3, "frame_id": 43, "absolute_frame_id": 903, "thread": "RBX Worker A", "ms": 0.7, "rebuilt": true},
            {"index": 4, "frame_id": 44, "absolute_frame_id": 904, "thread": "Main", "ms": 0.246, "rebuilt": false},
        ],
        "control": {"frames": 2, "entity": 0, "instance": 0, "materials": 0, "geometry": 0, "rebuild": 0, "finish": 0, "quiet": true},
    });
    // As text, so that key order counts.
    assert_eq!(
        format!("{:#}", report["structuredContent"]["fast_clusters"]),
        format!("{expected:#}"),
        "{report}"
    );
}

#[test]
fn profile_scopes_find_engine_labels_by_text() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let scopes = |arguments| mcp::call(root, root, "microprofiler_scopes", arguments);
    let names = |report: &Value| -> Vec<String> {
        report["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["scope"].as_str().unwrap().to_owned())
            .collect()
    };

    let first = scopes(json!({"query": "Physics step", "limit": 2}));
    let first = &first["structuredContent"];
    assert_eq!(
        names(first),
        ["physicsSteppedTotal", "physicsStepped"],
        "{first}"
    );
    assert_eq!(first["next_match"], 3);
    assert_eq!(first["matches"][0]["category"], "Physics Group");
    assert!(!first["matches"][0]["description"]
        .as_str()
        .unwrap()
        .is_empty());
    assert!(first.get("scopes").is_none());

    // The last page ends the list, and scopes known only by their explanation follow the names.
    let count = first["match_count"].as_u64().unwrap();
    assert!(count > 4, "{first}");
    let last = scopes(json!({"query": "physics step", "limit": 32, "start_match": count}));
    let last = &last["structuredContent"];
    assert_eq!(names(last).len(), 1, "{last}");
    assert!(last.get("next_match").is_none());
    let name = names(last)[0].to_lowercase();
    assert!(
        !(name.contains("physics") && name.contains("step")),
        "{last}"
    );

    // An exact label comes first, and group titles are not scopes.
    let exact = scopes(json!({"query": "$worldstep", "scopes": ["worldStep"]}));
    let exact = &exact["structuredContent"];
    assert_eq!(names(exact)[0], "worldStep", "{exact}");
    assert_eq!(exact["scopes"][0]["known"], true);
    let titles = scopes(json!({"query": "World Step", "limit": 32}));
    assert!(!names(&titles["structuredContent"]).contains(&"World Step".to_owned()));

    let none = scopes(json!({"query": "no such scope text"}));
    assert_eq!(
        none["structuredContent"],
        json!({"matches": [], "match_count": 0})
    );
    let bare = scopes(json!({}));
    assert_eq!(bare["isError"], true, "{bare}");
    assert!(bare.to_string().contains("query"), "{bare}");
}
