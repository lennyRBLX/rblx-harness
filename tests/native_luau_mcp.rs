#[path = "support/mcp.rs"]
mod mcp;

use serde_json::json;

#[test]
fn mcp_tools_are_studio_only_and_the_language_server_replaces_file_lookups() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let home = tempfile::tempdir().unwrap();
    let call = |tool, args| mcp::call(root, home.path(), tool, args);

    // File lookups and the file type checker are gone; the lsp_* tools stand in for them.
    let expected = [
        "api_access", "debug_console", "lsp_diagnostics", "lsp_edit", "lsp_inspect",
        "lsp_navigate", "lsp_symbols", "microprofiler_scopes", "microprofiler_snapshot",
        "performance_audit", "profile_flamegraph", "profile_frames", "profile_memory",
        "project_inspect", "script_hotspots", "studio_stats", "test_compare", "test_decode",
        "write_boilerplate",
    ];
    assert_eq!(rblx_harness::docs::mcp_tool_names(), expected);

    // A project that maps no place answers with a named error instead of guessing.
    let result = call("lsp_diagnostics", json!({}));
    assert_eq!(result["isError"], true, "{result}");
    assert!(result.to_string().contains("no-places"), "{result}");

    // write_boilerplate and performance_audit read and write Studio only: an unreachable
    // Studio is a named error, and nothing reaches the project.
    let studio = home.path().join("studio.sh");
    std::fs::write(&studio, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&studio, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let studio = studio.to_string_lossy().into_owned();
    let envs = [("ROBLOX_STUDIO_MCP", studio.as_str()), ("RBLX_HARNESS_TESTING", "1")];
    for (tool, args) in [
        ("write_boilerplate", json!({"kind": "module", "name": "Units", "studio_id": "absent"})),
        ("performance_audit", json!({"studio_id": "absent", "paths": ["ReplicatedStorage/Units"]})),
    ] {
        let result = mcp::call_env(root, home.path(), &envs, tool, args);
        assert_eq!(result["isError"], true, "{tool}: {result}");
    }
    assert_eq!(std::fs::read_dir(root).unwrap().count(), 0);
}
