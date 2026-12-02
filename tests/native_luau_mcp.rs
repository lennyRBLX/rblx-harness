#[path = "support/mcp.rs"]
mod mcp;

use serde_json::json;
use std::fs;

#[test]
fn luau_mcp_tools_resolve_a_shared_module_in_a_mapped_place() {
    for tool in ["lute", "argon", "luau-lsp"] {
        if !rblx_harness::gates::bundled_tool(tool).is_file() {
            println!("UNRUN|Luau MCP integration requires {tool}");
            return;
        }
    }
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    let call = |tool, args| mcp::call(root, root, tool, args);
    let created = call("write_boilerplate", json!({"kind":"module","name":"Units"}));
    let module = created["structuredContent"]["path"].as_str().unwrap();
    assert_eq!(module, "shared/src/ReplicatedStorage/Modules/Units.luau");
    assert_eq!(created["structuredContent"]["created"], true);

    let server = "server/Main.server.luau";
    fs::create_dir(root.join("server")).unwrap();
    fs::write(root.join(server), "--!strict\nreturn\n").unwrap();
    let mapping = json!({"name":"Lobby","tree":{
        "$className":"DataModel",
        "ReplicatedStorage":{"$path":"shared/src/ReplicatedStorage"},
        "ServerScriptService":{"$path":"server"}
    }});
    fs::write(root.join("Lobby.project.json"), mapping.to_string()).unwrap();
    let check = json!({"paths":[module, server]});
    let result = call("type_check", check.clone());
    assert_eq!(result["structuredContent"]["status"], "clean", "{result}");

    fs::write(
        root.join(module),
        concat!(
            "--!strict\n",
            "local Units = {}\n",
            "export type Distance = number\n",
            "-- Convert elapsed time into distance traveled.\n",
            "function Units.travel(seconds: number): Distance\n",
            "    return seconds * 4\n",
            "end\n",
            "return Units\n",
        ),
    )
    .unwrap();
    fs::write(
        root.join(server),
        concat!(
            "--!strict\n",
            "local Units = require(game:GetService(\"ReplicatedStorage\").Modules.Units)\n",
            "local distance: string = Units.travel(2)\n",
            "print(distance)\n",
        ),
    )
    .unwrap();
    let function = call("find_function", json!({"description":"elapsed time"}));
    let row = &function["structuredContent"]["matches"][0];
    assert_eq!(row["name"], "Units.travel", "{function}");
    assert_eq!(row["path"], module);
    let alias = call("find_type", json!({"name":"Distance","path":module}));
    assert_eq!(
        alias["structuredContent"]["matches"][0]["exported"], true,
        "{alias}"
    );
    let result = call("type_check", check);
    let report = &result["structuredContent"];
    assert_eq!(result["isError"], true, "{result}");
    assert_eq!(report["status"], "diagnostics", "{report}");
    assert_eq!(report["project"], "Lobby.project.json");
    assert!(
        report["diagnostics"].as_array().unwrap().iter().any(|row| {
            let message = row["message"].as_str().unwrap_or_default();
            row["path"] == server
                && row["line"] == 3
                && message.contains("number")
                && message.contains("string")
        }),
        "{report}"
    );
}
