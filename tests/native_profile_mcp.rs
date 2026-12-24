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
