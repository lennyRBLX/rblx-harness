//! The language-server broker against the real custom luau-lsp, a fake companion plugin (an
//! HTTP client posting a `/full` tree with virtual FilePaths) and a fake Studio transport that
//! supplies the scripts. This is also the offline half of spike T9.
#[path = "support/mcp.rs"]
mod mcp;

use flate2::{write::GzEncoder, Compression};
use rblx_harness::lsp::{port, probe_info, send, BrokerFiles};
use rblx_harness::source_digest::digest;
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");
const SUPPORTED: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));
/// Port 27531.
const PLACE: u64 = 12768 * 1000 + 7531;

const TYPES: &str = "--!strict\nexport type Item = { count: number }\nreturn {}\n";
const INVENTORY: &str = "--!strict
local Types = require(script.Parent.Types)
local Inventory = {}
--- Adds n to an item.
function Inventory.add(item: Types.Item, n: number): Types.Item
\treturn { count = item.count + n }
end
--[=[
\tEmpties an item.
]=]
function Inventory.clear(item: Types.Item): Types.Item
\treturn Inventory.add(item, -item.count)
end
return Inventory
";
const UTIL: &str = "--!strict
local Util = {}
Util.tint = Color3.new(1, 0, 0)
function Util.double(n: number): number
\treturn n * 2
end
return Util
";
const SERVER: &str = "--!strict
local ReplicatedStorage = game:GetService(\"ReplicatedStorage\")
local Inventory = require(ReplicatedStorage.Inventory)
local label: string = Inventory.add({ count = 1 }, 2)
Inventory.missing()
local Util = require(ReplicatedStorage[\"Util Kit\"])
local doubled: number = Util.double(3)
print(label, doubled, Util.tint)
";

fn scripts() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        ("ReplicatedStorage/Types", "ModuleScript", TYPES),
        ("ReplicatedStorage/Inventory", "ModuleScript", INVENTORY),
        ("ReplicatedStorage/Util Kit", "ModuleScript", UTIL),
        ("ServerScriptService/Server", "Script", SERVER),
    ]
}

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    project: PathBuf,
    state: PathBuf,
    wrapper: PathBuf,
}

impl Fixture {
    fn new(places: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_path_buf();
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        let lsp = bin.join("luau-lsp");
        fs::copy(Path::new(SOURCE).join("tools/luau-lsp/luau-lsp"), &lsp).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&lsp, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let project = home.join("p");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join(".roblox"), "").unwrap();
        fs::write(project.join("manifest.json"), "{\"schema\":1}").unwrap();
        fs::write(
            project.join("AGENTS.md"),
            format!("## places\n\n{places}\n"),
        )
        .unwrap();
        let state = home.join("studio.json");
        let wrapper = home.join("studio.sh");
        fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nexec /usr/bin/python3 '{}' '{}'\n",
                Path::new(SOURCE)
                    .join("tests/fixtures/lsp/fake_studio.py")
                    .display(),
                state.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
        }
        Self {
            _tmp: tmp,
            home,
            project,
            state,
            wrapper,
        }
    }

    fn write_state(&self, value: &Value) {
        fs::write(&self.state, value.to_string()).unwrap();
    }

    fn state(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    fn edit_state(&self, edit: impl FnOnce(&mut Value)) {
        let mut state = self.state();
        edit(&mut state);
        self.write_state(&state);
    }

    fn source(&self, path: &str) -> String {
        self.state()["scripts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["path"] == path)
            .unwrap()["source"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn command(&self) -> Command {
        let mut command = Command::new(BIN);
        command
            .env("HOME", &self.home)
            .env("ROBLOX_STUDIO_MCP", &self.wrapper)
            .env_remove("RBLX_HARNESS_TESTING")
            .arg("--root")
            .arg(&self.project);
        command
    }

    fn socket(&self) -> PathBuf {
        BrokerFiles::new(&self.home, &self.project).unwrap().socket
    }

    fn start(&self) -> Running {
        let child = self
            .command()
            .args(["lsp", "serve", "--idle-seconds", "120"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while send(
            &self.socket(),
            &json!({"op": "ping"}),
            Duration::from_secs(5),
        )
        .is_err()
        {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "broker did not answer"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        Running {
            socket: self.socket(),
            child: Some(child),
        }
    }

    fn query(&self, tool: &str, args: Value) -> anyhow::Result<Value> {
        send(
            &self.socket(),
            &json!({"op": "query", "tool": tool, "args": args}),
            Duration::from_secs(120),
        )
    }

    fn ok(&self, tool: &str, args: Value) -> Value {
        match self.query(tool, args.clone()) {
            Ok(v) => v,
            Err(e) => panic!("{tool} {args}: {e:#}"),
        }
    }

    fn stop(&self, mut broker: Running) {
        assert!(broker.stop(), "broker did not stop");
    }
}

/// A broker process that is stopped when the test ends, pass or fail.
struct Running {
    socket: PathBuf,
    child: Option<Child>,
}

impl Running {
    fn stop(&mut self) -> bool {
        let Some(mut child) = self.child.take() else {
            return true;
        };
        let _ = send(
            &self.socket,
            &json!({"op": "stop"}),
            Duration::from_secs(10),
        );
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(15) {
                let _ = child.kill();
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

fn studio_state(scripts: &[(&str, &str, &str)]) -> Value {
    json!({
        "place_id": PLACE,
        "scripts": scripts.iter().map(|(path, class, source)| json!({"path": path, "class": class, "source": source})).collect::<Vec<_>>(),
    })
}

/// The companion plugin's tree: every script carries `studio/<instance path>.luau`.
fn plugin_tree(scripts: &[(&str, &str, &str)]) -> Value {
    fn insert(node: &mut Value, segments: &[&str], prefix: &str, class: &str) {
        let name = segments[0];
        let path = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        let children = node["Children"].as_array_mut().unwrap();
        let index = match children.iter().position(|c| c["Name"] == name) {
            Some(i) => i,
            None => {
                let leaf = segments.len() == 1;
                let class_name = if leaf {
                    class
                } else if prefix.is_empty() {
                    name
                } else {
                    "Folder"
                };
                children.push(json!({
                    "Name": name, "ClassName": class_name,
                    "FilePaths": if leaf { json!([format!("studio/{path}.luau")]) } else { json!([]) },
                    "Children": [],
                }));
                children.len() - 1
            }
        };
        if segments.len() > 1 {
            insert(&mut children[index], &segments[1..], &path, class);
        }
    }
    let mut root =
        json!({"Name": "Game", "ClassName": "DataModel", "FilePaths": [], "Children": []});
    for (path, class, _) in scripts {
        let segments: Vec<&str> = path.split('/').collect();
        insert(&mut root, &segments, "", class);
    }
    json!({"tree": root})
}

fn post_tree(place_port: u16, tree: &Value) {
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(tree.to_string().as_bytes()).unwrap();
    let body = gz.finish().unwrap();
    let response = reqwest::blocking::Client::new()
        .post(format!("http://127.0.0.1:{place_port}/full"))
        .header("Content-Type", "application/json")
        .header("Content-Encoding", "gzip")
        .header("X-Luau-LSP-Client", "fake-plugin")
        .body(body)
        .send()
        .unwrap();
    assert!(response.status().is_success(), "{:?}", response.text());
}

/// Connects the fake plugin: waits for the server, posts the tree, waits for ownership.
fn connect_plugin(scripts: &[(&str, &str, &str)]) {
    connect_plugin_at(PLACE, scripts)
}

fn connect_plugin_at(place: u64, scripts: &[(&str, &str, &str)]) {
    let place_port = port(place);
    let start = Instant::now();
    while probe_info(place_port, Duration::from_millis(300)).is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "server never listened"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    post_tree(place_port, &plugin_tree(scripts));
    let info = probe_info(place_port, Duration::from_millis(500)).unwrap();
    assert_eq!(info["owned"], true, "{info}");
    assert_eq!(info["placeId"], place);
}

/// `luau-lsp analyze` on the same scripts as files with a sourcemap.
fn analyze(scripts: &[(&str, &str, &str)], target: &str) -> BTreeSet<(u64, u64, String)> {
    let dir = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for (path, class, source) in scripts {
        let file = format!(
            "src/{path}{}",
            if *class == "Script" {
                ".server.luau"
            } else {
                ".luau"
            }
        );
        let disk = dir.path().join(&file);
        fs::create_dir_all(disk.parent().unwrap()).unwrap();
        fs::write(&disk, source).unwrap();
        files.push((path.to_string(), class.to_string(), file));
    }
    let mut root = json!({"name": "Game", "className": "DataModel", "children": []});
    for (path, class, file) in &files {
        let segments: Vec<&str> = path.split('/').collect();
        let mut node = &mut root;
        for (i, segment) in segments.iter().enumerate() {
            let children = node["children"].as_array_mut().unwrap();
            let index = match children.iter().position(|c| c["name"] == *segment) {
                Some(i) => i,
                None => {
                    let leaf = i == segments.len() - 1;
                    let mut entry = json!({"name": segment,
                        "className": if leaf { class.as_str() } else if i == 0 { segment } else { "Folder" },
                        "children": []});
                    if leaf {
                        entry["filePaths"] = json!([file]);
                    }
                    children.push(entry);
                    children.len() - 1
                }
            };
            node = &mut children[index];
        }
    }
    fs::write(dir.path().join("sourcemap.json"), root.to_string()).unwrap();
    let target_file = &files.iter().find(|f| f.0 == target).unwrap().2;
    let tools = Path::new(SOURCE).join("tools");
    let out = Command::new(Path::new(SOURCE).join("tools/luau-lsp/luau-lsp"))
        .current_dir(dir.path())
        .args([
            "analyze",
            "--flag:LuauSolverV2=true",
            "--platform",
            "roblox",
            "--definitions",
        ])
        .arg(format!(
            "@roblox={}",
            tools.join("globalTypes.d.luau").display()
        ))
        .arg("--base-luaurc")
        .arg(tools.join("base.luaurc"))
        .args(["--sourcemap", "sourcemap.json"])
        .arg(target_file)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    let line = Regex::new(r"\((\d+),(\d+)\): (.*)$").unwrap();
    text.lines()
        .filter(|l| !l.starts_with('['))
        .filter_map(|l| line.captures(l))
        .map(|c| {
            (
                c[1].parse().unwrap(),
                c[2].parse().unwrap(),
                c[3].trim().to_string(),
            )
        })
        .collect()
}

fn lsp_rows(result: &Value) -> BTreeSet<(u64, u64, String)> {
    result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["line"].as_u64().unwrap(),
                d["column"].as_u64().unwrap(),
                d["message"].as_str().unwrap().trim().to_string(),
            )
        })
        .collect()
}

fn paths_of(result: &Value) -> BTreeSet<String> {
    result["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["path"].as_str().map(str::to_string))
        .collect()
}

#[test]
fn broker_serves_studio_scripts_through_the_custom_server() {
    if !SUPPORTED {
        println!("UNRUN|the custom luau-lsp build exists only for macOS arm64");
        return;
    }
    let f = Fixture::new(&format!("Fixture|{PLACE}"));
    let mut place = scripts();
    place.push(("ServerScriptService/Dup", "Script", "print(1)\n"));
    place.push(("ServerScriptService/Dup", "Script", "print(2)\n"));
    f.write_state(&studio_state(&place));
    let broker = f.start();
    let status = send(
        &f.socket(),
        &json!({"op": "status"}),
        Duration::from_secs(5),
    )
    .unwrap();
    let root_dir = PathBuf::from(status["workspace"].as_str().unwrap());
    connect_plugin(&place);

    // T9: diagnostics from didOpen documents at the plugin's virtual paths match analyze.
    let server = "ServerScriptService/Server";
    let result = f.ok("diagnostics", json!({"paths": [server]}));
    let expected = analyze(&scripts(), server);
    assert_eq!(lsp_rows(&result), expected, "{result:#}");
    assert!(
        expected
            .iter()
            .any(|d| d.2.contains("Expected this to be 'string', but got 'Item'")),
        "cross-script require types resolve: {expected:?}"
    );
    assert!(!result.to_string().contains("Unknown require"), "{result}");
    assert_eq!(result["plugin"], "connected");
    assert_eq!(result["sync"]["opened"], 4, "{result}");
    assert_eq!(result["errors"], 2);

    // Whole-place diagnostics skip and name the ambiguous duplicate.
    let all = f.ok("diagnostics", json!({}));
    assert_eq!(all["checked"], 4);
    assert_eq!(all["ambiguous"], json!(["ServerScriptService/Dup"]));
    let error = f
        .query("diagnostics", json!({"paths": ["ServerScriptService/Dup"]}))
        .unwrap_err();
    assert!(error.to_string().starts_with("ambiguous:"), "{error}");

    // A request with no Studio change costs one diff call and no read.
    let calls = f.state()["calls"].as_array().unwrap().len();
    f.ok("diagnostics", json!({"paths": [server]}));
    let state = f.state();
    let new: Vec<&Value> = state["calls"].as_array().unwrap()[calls..].iter().collect();
    assert_eq!(new, vec![&json!("sync:diff")]);

    // Hover with Moonwave comments in both forms.
    let hover = f.ok(
        "inspect",
        json!({"kind": "hover", "path": server, "line": 4, "column": 33}),
    );
    let text = hover["text"].as_str().unwrap();
    assert!(
        text.contains("function Inventory.add(item: Item, n: number): Item"),
        "{text}"
    );
    assert!(text.contains("Adds n to an item."), "{text}");
    let hover = f.ok(
        "inspect",
        json!({"kind": "hover", "path": "ReplicatedStorage/Inventory", "line": 11, "column": 20}),
    );
    assert!(
        hover["text"].as_str().unwrap().contains("Empties an item."),
        "{hover}"
    );
    // A script whose name needs URI escaping resolves too.
    let hover = f.ok(
        "inspect",
        json!({"kind": "hover", "path": server, "line": 7, "column": 31}),
    );
    assert!(
        hover["text"].as_str().unwrap().contains("double"),
        "{hover}"
    );

    // Definition, type definition, references.
    let definition = f.ok(
        "navigate",
        json!({"kind": "definition", "path": server, "line": 4, "column": 33}),
    );
    let item = &definition["items"][0];
    assert_eq!(item["path"], "ReplicatedStorage/Inventory", "{definition}");
    assert_eq!(item["line"], 5, "{definition}");
    assert!(item["excerpt"]
        .as_str()
        .unwrap()
        .starts_with("function Inventory.add"));
    f.ok(
        "navigate",
        json!({"kind": "type_definition", "path": server, "line": 4, "column": 7}),
    );
    let references = f.ok("navigate", json!({"kind": "references", "path": "ReplicatedStorage/Inventory", "line": 5, "column": 20}));
    let paths = paths_of(&references);
    assert!(
        paths.contains(server) && paths.contains("ReplicatedStorage/Inventory"),
        "{references}"
    );
    assert!(
        !references.to_string().contains("file://"),
        "outputs carry instance paths"
    );

    // Call hierarchy and document links.
    let incoming = f.ok("navigate", json!({"kind": "incoming_calls", "path": "ReplicatedStorage/Inventory", "line": 5, "column": 20}));
    assert!(incoming["item"]["name"].is_string(), "{incoming}");
    f.ok("navigate", json!({"kind": "outgoing_calls", "path": "ReplicatedStorage/Inventory", "line": 11, "column": 20}));
    f.ok("navigate", json!({"kind": "links", "path": server}));

    // Symbols and folding.
    let symbols = f.ok(
        "symbols",
        json!({"kind": "document", "path": "ReplicatedStorage/Inventory"}),
    );
    assert!(symbols["total"].as_u64().unwrap() > 0, "{symbols}");
    let workspace = f.ok("symbols", json!({"kind": "workspace", "query": "double"}));
    assert!(
        paths_of(&workspace).contains("ReplicatedStorage/Util Kit"),
        "{workspace}"
    );
    let folding = f.ok(
        "symbols",
        json!({"kind": "folding", "path": "ReplicatedStorage/Inventory"}),
    );
    assert!(folding["total"].as_u64().unwrap() > 0, "{folding}");

    // Signature help, inlay hints, completion, colors, semantic tokens.
    let signature = f.ok(
        "inspect",
        json!({"kind": "signature_help", "path": server, "line": 4, "column": 37}),
    );
    assert!(
        signature["signatures"][0]["label"]
            .as_str()
            .unwrap_or("")
            .contains("item"),
        "{signature}"
    );
    f.ok(
        "inspect",
        json!({"kind": "inlay_hints", "path": "ReplicatedStorage/Inventory"}),
    );
    let completion = f.ok(
        "inspect",
        json!({"kind": "completion", "path": server, "line": 5, "column": 11}),
    );
    assert!(
        completion["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["label"] == "missing" || i["label"] == "add"),
        "{completion}"
    );
    let colors = f.ok(
        "inspect",
        json!({"kind": "colors", "path": "ReplicatedStorage/Util Kit"}),
    );
    assert_eq!(colors["items"][0]["hex"], "#ff0000", "{colors}");
    let tokens = f.ok(
        "inspect",
        json!({"kind": "semantic_tokens", "path": server, "line": 1, "end_line": 3}),
    );
    assert!(tokens["total"].as_u64().unwrap() > 0, "{tokens}");
    f.ok(
        "edit",
        json!({"kind": "code_actions", "path": server, "line": 5, "column": 1}),
    );

    // Rename across scripts and apply it to Studio in one batch.
    let preview = f.ok("edit", json!({"kind": "rename", "path": "ReplicatedStorage/Inventory", "line": 5, "column": 20, "new_name": "insert"}));
    assert_eq!(preview["applied"], false);
    assert_eq!(f.source(server), SERVER, "preview writes nothing");
    let applied = f.ok("edit", json!({"kind": "rename", "path": "ReplicatedStorage/Inventory", "line": 5, "column": 20, "new_name": "insert", "apply": true}));
    assert_eq!(applied["write"]["status"], "committed", "{applied}");
    assert!(f
        .source(server)
        .contains("Inventory.insert({ count = 1 }, 2)"));
    assert!(f
        .source("ReplicatedStorage/Inventory")
        .contains("function Inventory.insert("));
    assert!(f
        .source("ReplicatedStorage/Inventory")
        .contains("return Inventory.insert(item"));
    let after = f.ok("diagnostics", json!({"paths": [server]}));
    assert_eq!(after["errors"], 2, "{after}");
    assert_eq!(
        after["sync"]["changed"], 0,
        "written texts were already in the documents"
    );

    // A human edit in Studio shows in the next request.
    f.edit_state(|state| {
        for script in state["scripts"].as_array_mut().unwrap() {
            if script["path"] == server {
                let text = script["source"]
                    .as_str()
                    .unwrap()
                    .replace("Inventory.missing()\n", "");
                script["source"] = json!(text);
            }
        }
    });
    let edited = f.ok("diagnostics", json!({"paths": [server]}));
    assert_eq!(edited["sync"]["changed"], 1, "{edited}");
    assert_eq!(edited["errors"], 1, "{edited}");

    // A removed script closes; a new one opens.
    f.edit_state(|state| {
        let scripts = state["scripts"].as_array_mut().unwrap();
        scripts.retain(|s| s["path"] != "ServerScriptService/Dup");
        scripts.push(
            json!({"path": "ServerScriptService/Dup", "class": "Script", "source": "print(3)\n"}),
        );
    });
    let reopened = f.ok("diagnostics", json!({"paths": ["ServerScriptService/Dup"]}));
    assert_eq!(reopened["sync"]["opened"], 1, "{reopened}");

    // A crashed server restarts; the plugin resends its tree to the new session.
    let status = send(
        &f.socket(),
        &json!({"op": "status"}),
        Duration::from_secs(5),
    )
    .unwrap();
    let pid = status["places"][0]["pid"].as_u64().unwrap();
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
    let start = Instant::now();
    loop {
        let status = send(
            &f.socket(),
            &json!({"op": "status"}),
            Duration::from_secs(5),
        )
        .unwrap();
        let now = status["places"][0]["pid"].as_u64();
        if now.is_some() && now != Some(pid) && status["places"][0]["state"] == "listening" {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "no restart: {status}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    let mut current = scripts();
    current.push(("ServerScriptService/Dup", "Script", ""));
    connect_plugin(&current);
    let restarted = f.ok("diagnostics", json!({"paths": [server]}));
    assert_eq!(restarted["errors"], 1, "{restarted}");
    assert_eq!(restarted["sync"]["opened"], 5, "{restarted}");

    // A closed place names itself and its port.
    f.edit_state(|state| state["closed"] = json!(true));
    let error = f.query("diagnostics", json!({})).unwrap_err().to_string();
    assert!(error.starts_with("place-not-connected:"), "{error}");
    assert!(
        error.contains(&format!("127.0.0.1:{}", port(PLACE))),
        "{error}"
    );

    // The CLI reaches the same broker.
    f.edit_state(|state| state["closed"] = json!(false));
    let out = f
        .command()
        .args([
            "lsp",
            "query",
            "symbols",
            "--args",
            r#"{"kind":"workspace","query":"double"}"#,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("Util Kit"));
    let status = f.command().args(["lsp", "status"]).output().unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(
        status.contains(&format!(
            "lsp:Fixture|LISTENING|127.0.0.1:{}|plugin:connected",
            port(PLACE)
        )),
        "{status}"
    );

    // No script text on disk: the workspace root stays empty and the broker files hold none.
    assert_eq!(fs::read_dir(&root_dir).unwrap().count(), 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&root_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    for entry in fs::read_dir(f.home.join(".cache/harness/lsp")).unwrap() {
        let path = entry.unwrap().path();
        if let Ok(text) = fs::read_to_string(&path) {
            assert!(
                !text.contains("Inventory"),
                "{} holds script text",
                path.display()
            );
        }
    }
    f.stop(broker);
    assert!(!f.socket().exists(), "socket removed on exit");
    assert!(!root_dir.exists(), "workspace root removed on exit");
}

#[test]
fn broker_names_port_conflicts_and_held_ports() {
    if !SUPPORTED {
        println!("UNRUN|the custom luau-lsp build exists only for macOS arm64");
        return;
    }
    let held_id = 12768 * 3 + 7533;
    let holder = std::net::TcpListener::bind(("127.0.0.1", port(held_id))).unwrap();
    let a = 12768 * 5 + 7532;
    let f = Fixture::new(&format!("A|{a}\nB|{}\nHeld|{held_id}", a + 12768));
    f.write_state(&studio_state(&[]));
    let broker = f.start();
    let status = send(
        &f.socket(),
        &json!({"op": "status"}),
        Duration::from_secs(5),
    )
    .unwrap();
    let error = |name: &str| {
        status["places"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap()["error"]
            .as_str()
            .unwrap_or("")
            .to_string()
    };
    assert!(
        error("A").starts_with("port-conflict: places A and B share"),
        "{status}"
    );
    assert!(error("B").starts_with("port-conflict:"), "{status}");
    assert!(error("Held").starts_with("port-held:"), "{status}");
    let query = f.query("diagnostics", json!({"place": "A"})).unwrap_err();
    assert!(query.to_string().starts_with("port-conflict:"), "{query}");
    let lines = f.command().args(["lsp", "status"]).output().unwrap();
    let lines = String::from_utf8_lossy(&lines.stdout);
    assert!(lines.contains("lsp:Held|BLOCKED|"), "{lines}");
    drop(holder);
    f.stop(broker);
}

/// Port 27540, apart from the other broker tests.
const REVIEW_PLACE: u64 = 12768 * 7 + 7540;

#[test]
fn broker_baselines_feed_studio_diffs_checks_consoles_and_inspection() {
    if !SUPPORTED || !rblx_harness::gates::bundled_tool("lute").is_file() {
        println!("UNRUN|needs the custom luau-lsp build (macOS arm64) and tools/bin/lute");
        return;
    }
    let f = Fixture::new(&format!("Review|{REVIEW_PLACE}"));
    let mut state = studio_state(&scripts());
    state["place_id"] = json!(REVIEW_PLACE);
    f.write_state(&state);
    let broker = f.start();
    connect_plugin_at(REVIEW_PLACE, &scripts());

    // A baseline held in broker memory; a Studio edit after it shows in `inspect diff --studio`.
    let taken = send(
        &f.socket(),
        &json!({"op": "snapshot", "key": "lease-1"}),
        Duration::from_secs(120),
    )
    .unwrap();
    assert_eq!(taken["places"][0]["status"], "taken", "{taken}");
    f.edit_state(|state| {
        for script in state["scripts"].as_array_mut().unwrap() {
            if script["path"] == "ReplicatedStorage/Util Kit" {
                let text = script["source"].as_str().unwrap().replace("n * 2", "n * 3");
                script["source"] = json!(text);
            }
        }
    });
    let diff = f
        .command()
        .args(["inspect", "diff", "--studio", "--key", "lease-1"])
        .output()
        .unwrap();
    assert_eq!(diff.status.code(), Some(0), "{diff:?}");
    let report: Value = serde_json::from_slice(&diff.stdout).unwrap();
    assert_eq!(report["changed"], 1, "{report}");
    let item = &report["items"][0];
    assert_eq!(item["path"], "ReplicatedStorage/Util Kit");
    assert_eq!(item["state"], "changed");
    assert_eq!(item["hunk"]["line"], 5, "{item}");
    assert_eq!(item["hunk"]["diff"], "-\treturn n * 2\n+\treturn n * 3\n", "{item}");
    let missing = f
        .command()
        .args(["inspect", "diff", "--studio", "--key", "nobody"])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stdout).contains("no-baseline"));

    // `check studio`: language-server errors plus rule findings for the named script.
    let server = "ServerScriptService/Server";
    let checked = f
        .command()
        .args(["check", "studio", "--studio-id", "fake", "--path", server, "--only", "replication", "--json"])
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&checked.stdout)
        .unwrap_or_else(|_| panic!("{checked:?}"));
    assert_eq!(checked.status.code(), Some(2), "{report}");
    assert_eq!(report["place"], "Review");
    assert_eq!(report["lsp"]["errors"], 2, "{report}");
    assert_eq!(report["rules"][0]["family"], "replication", "{report}");
    assert_eq!(report["source"]["read"], "broker", "{report}");

    // The hook reads through the broker's digest cache: no unchanged text is fetched again.
    f.edit_state(|state| state["calls"] = json!([]));

    // The multi_edit hook form reads the event and answers in hook JSON.
    let event = json!({"hook_event_name": "PostToolUse", "tool_name": "mcp__Roblox_Studio__multi_edit",
        "tool_input": {"file_path": "game.ServerScriptService.Server", "studio_id": "fake",
                       "datamodel_type": "Edit", "edits": []}});
    let mut hook = f
        .command()
        .args(["check", "studio", "--changed", "--only", "replication"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    hook.stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let out = hook.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(answer["decision"], "block", "{answer}");
    let context = answer["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert!(context.contains("ServerScriptService/Server:4:"), "{context}");
    let calls = f.state()["calls"].clone();
    assert!(
        calls.as_array().unwrap().iter().any(|c| c == "read:start"),
        "{calls}"
    );
    assert!(!calls.as_array().unwrap().iter().any(|c| c == "read:want"), "{calls}");

    // debug_console names frames by instance path and, with a place, their function.
    fs::write(
        f.project.join("console.log"),
        "ReplicatedStorage.Inventory:6: attempt to perform arithmetic\nStack Begin\nScript 'ReplicatedStorage.Inventory', Line 6\nStack End\n",
    )
    .unwrap();
    let wrapper = f.wrapper.to_string_lossy().into_owned();
    let envs = [("ROBLOX_STUDIO_MCP", wrapper.as_str()), ("RBLX_HARNESS_TESTING", "1")];
    let console = mcp::call_env(
        &f.project,
        &f.home,
        &envs,
        "debug_console",
        json!({"path": "console.log", "place": "Review"}),
    );
    let page = &console["structuredContent"];
    let frame = page["events"][0]["frames"][0].as_str().unwrap_or("");
    assert!(frame.starts_with("ReplicatedStorage/Inventory:6 "), "{page}");
    assert!(frame.contains("add"), "{page}");
    assert_eq!(page["functions"]["status"], "named", "{page}");

    // project_inspect adds the place's scripts and their top-level symbols.
    let inspected = mcp::call_env(
        &f.project,
        &f.home,
        &envs,
        "project_inspect",
        json!({"place": "Review", "symbols": true}),
    );
    let studio = &inspected["structuredContent"]["studio"];
    assert_eq!(studio["status"], "connected", "{inspected}");
    let inventory = studio["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["path"] == "ReplicatedStorage/Inventory")
        .unwrap_or_else(|| panic!("{studio}"));
    assert_eq!(
        inventory["symbols"],
        json!(["Types", "Inventory", "Inventory.add", "Inventory.clear"]),
        "{inventory}"
    );
    assert!(inspected["structuredContent"]["places"]
        .as_array()
        .unwrap()
        .contains(&json!("Review")));
    f.stop(broker);
}

/// Drafts are the text every answer describes, and one script Studio cannot send as UTF-8 stays
/// closed and named while the rest of the place answers.
#[test]
fn broker_reads_drafts_and_leaves_out_scripts_that_are_not_utf_8() {
    if !SUPPORTED {
        println!("UNRUN|the custom luau-lsp build exists only for macOS arm64");
        return;
    }
    const PLACE_TEXT: u64 = PLACE + 5;
    const BROKEN: &str = "ServerScriptService/Broken";
    let f = Fixture::new(&format!("Text|{PLACE_TEXT}"));
    let mut list = scripts();
    list.push((BROKEN, "Script", "print(1)\n"));
    let mut state = studio_state(&list);
    state["place_id"] = json!(PLACE_TEXT);
    state["scripts"][4]["not_utf8"] = json!(true);
    f.write_state(&state);
    let broker = f.start();
    connect_plugin_at(PLACE_TEXT, &list);

    // The first sync, a full read, answers for the other scripts and names the broken one.
    let place = f.ok("diagnostics", json!({}));
    assert_eq!(place["checked"], 4, "{place}");
    assert_eq!(place["not_utf8"], json!([BROKEN]), "{place}");
    assert!(place.get("drafts").is_none(), "{place}");
    for (tool, args) in [
        ("diagnostics", json!({"paths": [BROKEN]})),
        ("symbols", json!({"kind": "document", "path": "ServerScriptService.Broken"})),
        ("script", json!({"path": BROKEN})),
    ] {
        let error = f.query(tool, args).unwrap_err().to_string();
        assert!(error.contains("not-utf8:") && error.contains(BROKEN), "{tool}: {error}");
    }

    // A draft replaces the stored text for the language server, reads and rules. The stored
    // source stays the one a write is checked against.
    let util = "ReplicatedStorage/Util Kit";
    let draft = UTIL.replace("Util.double", "Util.triple");
    f.edit_state(|s| s["scripts"][2]["editor"] = json!(draft));
    let outline = f.ok("symbols", json!({"kind": "document", "path": util}));
    let names = outline["items"].to_string();
    assert!(names.contains("Util.triple") && !names.contains("Util.double"), "{outline}");
    assert_eq!(outline["drafts"], json!([util]), "{outline}");
    assert_eq!(outline["sync"]["changed"], 1, "{outline}");
    let read = f.ok("script", json!({"path": util, "find": "Util.triple"}));
    assert_eq!((&read["draft"], &read["matches"]), (&json!(true), &json!(1)), "{read}");
    assert_eq!(read["digest"], digest(UTIL.as_bytes()), "{read}");
    let rules = send(
        &f.socket(),
        &json!({"op": "rules", "paths": [util, BROKEN], "families": ["correctness"]}),
        Duration::from_secs(120),
    )
    .unwrap();
    assert_eq!(rules["resolved"], json!([util]), "{rules}");
    assert_eq!(rules["source"]["drafts"], json!([util]), "{rules}");
    assert_eq!(rules["source"]["not_utf8"], json!([BROKEN]), "{rules}");
    let reason = rules["missing"][0]["reason"].as_str().unwrap();
    assert!(reason.starts_with("not-utf8:"), "{rules}");

    // A script stored again as UTF-8 opens, one that breaks closes, and a discarded draft goes.
    f.edit_state(|s| {
        s["scripts"][4]["not_utf8"] = json!(false);
        s["scripts"][3]["not_utf8"] = json!(true);
        s["scripts"][2].as_object_mut().unwrap().remove("editor");
    });
    let after = f.ok("diagnostics", json!({}));
    assert_eq!(after["not_utf8"], json!(["ServerScriptService/Server"]), "{after}");
    assert!(after.get("drafts").is_none(), "{after}");
    let sync = &after["sync"];
    assert_eq!(
        (&sync["opened"], &sync["changed"], &sync["closed"]),
        (&json!(1), &json!(1), &json!(1)),
        "{after}"
    );
    f.stop(broker);
}

/// An outline lists functions, types and top-level names in pages, and `name` stands in for a
/// column: a wrong position is an error that names what the line holds.
#[test]
fn lsp_outlines_page_and_names_give_positions() {
    if !SUPPORTED {
        println!("UNRUN|the custom luau-lsp build exists only for macOS arm64");
        return;
    }
    const PLACE_NAMES: u64 = PLACE + 6;
    let f = Fixture::new(&format!("Names|{PLACE_NAMES}"));
    let mut long = String::from("--!strict\nexport type Row = { id: number }\nlocal Long = {}\n");
    for i in 1..=300 {
        long += &format!("function Long.step{i}(row: Row): number\n\tlocal held{i} = row.id\n\treturn held{i}\nend\n");
    }
    long += "return Long\n";
    let mut list = scripts();
    list.push(("ServerScriptService/Long", "ModuleScript", long.as_str()));
    let mut state = studio_state(&list);
    state["place_id"] = json!(PLACE_NAMES);
    f.write_state(&state);
    let broker = f.start();
    connect_plugin_at(PLACE_NAMES, &list);
    f.ok("diagnostics", json!({}));

    // Every page fits a result, the pages join up, and no local or parameter is among the rows.
    let outline = |all: bool| {
        let (mut rows, mut cursor, mut pages) = (Vec::new(), json!(0), 0);
        while !cursor.is_null() {
            let args = json!({"kind": "document", "path": "ServerScriptService/Long",
                              "cursor": cursor, "all": all});
            let page = f.ok("symbols", args);
            assert!(page.to_string().chars().count() <= 12_000, "page {pages} is too long");
            rows.extend(page["items"].as_array().unwrap().clone());
            assert_eq!(page["path"], "ServerScriptService/Long", "{}", page["path"]);
            cursor = page["next_cursor"].clone();
            pages += 1;
        }
        assert!(pages > 1, "{pages} pages");
        rows
    };
    let short = outline(false);
    assert_eq!(short.len(), 302, "{:?}", &short[..3]);
    assert_eq!(short[0], json!({"name": "Row", "kind": short[0]["kind"], "line": 2}));
    assert_eq!(short[1], json!({"name": "Long", "kind": "variable", "line": 3}));
    assert_eq!(
        short[2],
        json!({"name": "Long.step1", "kind": "function", "line": 4, "end_line": 7})
    );
    let full = outline(true);
    assert_eq!(full.len(), 902, "{:?}", &full[..5]);
    assert!(full.iter().any(|row| row["name"] == "held300" && row["container"] == "Long.step300"));

    // A name with its line finds the column; a dotted one points at its last part.
    let server = "ServerScriptService/Server";
    let inventory = "ReplicatedStorage/Inventory";
    for name in ["add", "Inventory.add"] {
        let hover = f.ok("inspect", json!({"kind": "hover", "path": server, "line": 4, "name": name}));
        assert!(hover["text"].as_str().unwrap().contains("Adds n to an item."), "{hover}");
        assert_eq!(hover["at"], json!({"line": 4, "column": 33, "name": "add"}), "{hover}");
    }
    // A name alone starts at its declaration in the script.
    let by_position = f.ok(
        "navigate",
        json!({"kind": "references", "path": inventory, "line": 5, "column": 20}),
    );
    let by_name = f.ok("navigate", json!({"kind": "references", "path": inventory, "name": "add"}));
    assert_eq!(by_name["items"], by_position["items"], "{by_name}");
    assert!(by_name["total"].as_u64().unwrap() >= 3, "{by_name}");
    assert_eq!(by_name["at"], json!({"line": 5, "column": 20, "name": "add"}), "{by_name}");
    let calls = f.ok("navigate", json!({"kind": "incoming_calls", "path": inventory, "name": "add"}));
    assert!(calls["item"]["name"].is_string(), "{calls}");
    // Signature help opens inside the call; completion completes the name.
    let signature = f.ok(
        "inspect",
        json!({"kind": "signature_help", "path": server, "line": 4, "name": "add"}),
    );
    let label = signature["signatures"][0]["label"].as_str().unwrap_or("");
    assert!(label.contains("item"), "{signature}");
    let completion = f.ok(
        "inspect",
        json!({"kind": "completion", "path": server, "line": 5, "name": "Inventory"}),
    );
    assert_eq!(completion["prefix"], "inventory", "{completion}");

    // A position off a name lists the names on its line.
    let error = |tool: &str, args: Value| f.query(tool, args).unwrap_err().to_string();
    for (tool, kind, column) in [("navigate", "references", 32), ("inspect", "hover", 1)] {
        let args = json!({"kind": kind, "path": server, "line": 4, "column": column});
        let error = error(tool, args);
        assert!(error.starts_with("bad-position:"), "{error}");
        assert!(error.contains("Inventory (column 23), add (column 33)"), "{error}");
    }
    let absent = error(
        "navigate",
        json!({"kind": "definition", "path": server, "line": 5, "name": "add"}),
    );
    assert!(absent.contains("Inventory (column 1), missing (column 11)"), "{absent}");
    // A name the script only uses, one on several declarations and one it lacks say so.
    let used = error("navigate", json!({"kind": "definition", "path": server, "name": "add"}));
    assert!(used.starts_with("not-found:") && used.contains("that uses it: 4"), "{used}");
    let many = error(
        "inspect",
        json!({"kind": "hover", "path": "ServerScriptService/Long", "name": "row"}),
    );
    assert!(many.starts_with("ambiguous:"), "{many}");
    let none = error("inspect", json!({"kind": "hover", "path": server, "name": "Nowhere"}));
    assert!(none.contains("no name Nowhere"), "{none}");
    let both = error(
        "inspect",
        json!({"kind": "hover", "path": server, "line": 4, "column": 33, "name": "add"}),
    );
    assert!(both.starts_with("bad-request:"), "{both}");
    f.stop(broker);
}

#[test]
fn sync_program_reports_changes_under_lute() {
    let lute = rblx_harness::gates::bundled_tool("lute");
    if !lute.is_file() {
        println!("UNRUN|the sync Luau test requires tools/bin/lute");
        return;
    }
    let mock = include_str!("fixtures/studio_link/lute_driver.luau");
    let mock = &mock[..mock.find("--@PROGRAM_READ").unwrap()];
    let driver = format!(
        "{mock}\nlocal function syncProgram(RequestJson)\n{}\n{}\nend\n{}",
        include_str!("../src/studio_link/common.luau"),
        include_str!("../src/lsp/sync.luau"),
        include_str!("fixtures/lsp/sync_driver.luau"),
    );
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("driver.luau");
    fs::write(&script, driver).unwrap();
    let out = Command::new(lute).arg("run").arg(&script).output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success() && text.contains("SYNC_OK"), "{text}");
}
