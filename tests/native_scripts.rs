//! `read_script`, `edit_script` and the hook that points Studio's script tools at them: dotted
//! names, plain-text search, pages, drafts and playtests, against the real luau-lsp broker and
//! the guards fake Studio.
#[path = "support/mcp.rs"]
mod mcp;

use rblx_harness::lsp::{send, BrokerFiles};
use rblx_harness::source_digest::digest;
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const SOURCE: &str = env!("CARGO_MANIFEST_DIR");
const SUPPORTED: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));
/// Ports 28127 to 28130, apart from the other broker tests.
const READ_PLACE: u64 = 12768 * 17 + 8127;
const EDIT_PLACE: u64 = 12768 * 17 + 8128;
const SEARCH_PLACE: u64 = 12768 * 17 + 8129;
const SCHEMA_PLACE: u64 = 12768 * 17 + 8130;

const COMBAT: &str = "ServerScriptService/Tests/LIVE.Combat";
const COMBAT_ARRAY: &str = r#"["ServerScriptService","Tests","LIVE.Combat"]"#;
const COMBAT_SOURCE: &str = "--!strict\nlocal Loader = require(script.Parent.Loader)\nLoader.Load(1)\nlocal pattern = \"a.b%c\"\nprint(\"axbzc\", pattern)\n\tLoader.Load(2)\n";
/// Longest result a client may see before it saves the text to disk.
const PAGE_CHARS: usize = 12_000;

fn executable(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    project: PathBuf,
    state: PathBuf,
    wrapper: PathBuf,
    place: u64,
}

impl Fixture {
    fn new(place: u64, scripts: Value) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().to_path_buf();
        let bin = home.join(".local/bin");
        fs::create_dir_all(&bin).unwrap();
        fs::copy(
            Path::new(SOURCE).join("tools/luau-lsp/luau-lsp"),
            bin.join("luau-lsp"),
        )
        .unwrap();
        let cache = home.join(".cache/harness");
        fs::create_dir_all(&cache).unwrap();
        fs::write(
            cache.join("api_globals.luau"),
            r#"return { services = { "Players", "ReplicatedStorage", "ServerScriptService", "Workspace" } }"#,
        )
        .unwrap();
        let project = home.join("p");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("manifest.json"), "{\"schema\":1}").unwrap();
        fs::write(
            project.join("AGENTS.md"),
            format!("# Game\n\n## places\n\nGame|{place}\n"),
        )
        .unwrap();
        let state = home.join("studio.json");
        let wrapper = home.join("studio.sh");
        executable(
            &wrapper,
            &format!(
                "#!/bin/sh\nexec /usr/bin/python3 '{}' '{}'\n",
                Path::new(SOURCE)
                    .join("tests/fixtures/guards/fake_studio.py")
                    .display(),
                state.display()
            ),
        );
        let fixture = Self {
            _tmp: tmp,
            home,
            project,
            state,
            wrapper,
            place,
        };
        fixture.write_state(&json!({"place_id": place, "scripts": scripts, "instances": []}));
        fixture.set_mode("Edit");
        fixture
    }

    fn write_state(&self, state: &Value) {
        fs::write(&self.state, state.to_string()).unwrap();
    }

    fn state(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    /// The `mode` Studio lists for the place: `Edit` or `Play`.
    fn set_mode(&self, mode: &str) {
        let mut state = self.state();
        state["studios"] = json!([{"id": "fake", "name": "Game", "mode": mode, "active": true,
                                   "placeId": self.place, "persistedToCloud": true}]);
        self.write_state(&state);
    }

    fn set_script(&self, path: &str, key: &str, value: Value) {
        let mut state = self.state();
        for script in state["scripts"].as_array_mut().unwrap() {
            if script["path"] == path {
                script[key] = value.clone();
            }
        }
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

    fn commits(&self) -> u64 {
        self.state()["commits"].as_u64().unwrap_or(0)
    }

    fn start(&self) -> Broker {
        let socket = BrokerFiles::new(&self.home, &self.project).unwrap().socket;
        let child = Command::new(BIN)
            .env("HOME", &self.home)
            .env("ROBLOX_STUDIO_MCP", &self.wrapper)
            .env_remove("RBLX_HARNESS_TESTING")
            .arg("--root")
            .arg(&self.project)
            .args(["lsp", "serve", "--idle-seconds", "120"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while send(&socket, &json!({"op": "ping"}), Duration::from_secs(5)).is_err() {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "broker did not answer"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        Broker { socket, child }
    }

    fn call(&self, tool: &str, args: Value) -> Value {
        let wrapper = self.wrapper.to_string_lossy();
        let envs = [
            ("ROBLOX_STUDIO_MCP", wrapper.as_ref()),
            ("RBLX_HARNESS_TESTING", "1"),
        ];
        mcp::call_env(&self.project, &self.home, &envs, tool, args)
    }

    /// The structured result of a call that must succeed.
    fn ok(&self, tool: &str, args: Value) -> Value {
        let result = self.call(tool, args.clone());
        assert_ne!(result["isError"], true, "{tool} {args}: {result}");
        let content = result["structuredContent"].clone();
        assert!(content.is_object(), "{tool} {args}: {result}");
        content
    }

    /// The message of a call that must fail.
    fn error(&self, tool: &str, args: Value) -> String {
        let result = self.call(tool, args.clone());
        assert_eq!(result["isError"], true, "{tool} {args}: {result}");
        result["content"][0]["text"].as_str().unwrap().to_string()
    }
}

/// A broker process that is stopped when the test ends, pass or fail.
struct Broker {
    socket: PathBuf,
    child: Child,
}

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = send(
            &self.socket,
            &json!({"op": "stop"}),
            Duration::from_secs(10),
        );
        let start = Instant::now();
        while self.child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(15) {
                let _ = self.child.kill();
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// `text` as numbered lines from `first`, the way results show them.
fn numbered(source: &str, first: usize, last: usize) -> String {
    source
        .lines()
        .enumerate()
        .map(|(i, line)| (i + 1, line))
        .filter(|(n, _)| (first..=last).contains(n))
        .map(|(n, line)| format!("{n}→{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------------------------
// read_script

#[test]
fn read_script_pages_dotted_scripts_finds_plain_text_and_marks_drafts() {
    if !SUPPORTED {
        println!("UNRUN|the custom luau-lsp build exists only for macOS arm64");
        return;
    }
    let long: String = (1..=2000)
        .map(|i| format!("\tlocal value{i} = \"é{i}\" -- line {i} of a long script\n"))
        .collect();
    let blob = format!(
        "local a = 1\nlocal blob = \"{}\"\nreturn blob\n",
        "x\"".repeat(20_000)
    );
    let draft: String = (1..=1500)
        .map(|i| format!("print(\"draft é {i}\")\n"))
        .collect();
    let f = Fixture::new(
        READ_PLACE,
        json!([
            {"path": COMBAT, "class": "Script", "source": COMBAT_SOURCE},
            {"path": "ServerScriptService/Main", "class": "Script", "source": "print(1)\n"},
            {"path": "ServerScriptService/Tests/Long.spec", "class": "ModuleScript", "source": long},
            {"path": "ServerScriptService/Tests/Blob", "class": "ModuleScript", "source": blob},
            {"path": "ServerScriptService/Tests/Twin", "class": "Script", "source": "print(1)\n"},
            {"path": "ServerScriptService/Tests/Twin", "class": "Script", "source": "print(2)\n"},
            // Studio can hold an empty stored source while the editor shows a draft.
            {"path": "ServerScriptService/Tests/Draft.spec", "class": "ModuleScript",
             "source": "", "editor": draft},
        ]),
    );
    let broker = f.start();

    // D2: an array and a `/` path, whole and by range, by place, by studio_id and by neither.
    for path in [COMBAT, COMBAT_ARRAY] {
        let whole = f.ok("read_script", json!({"place": "Game", "path": path}));
        assert_eq!(whole["path"], COMBAT, "{whole}");
        assert_eq!(whole["class_name"], "Script", "{whole}");
        assert_eq!(whole["text"], numbered(COMBAT_SOURCE, 1, 6), "{whole}");
        assert_eq!(whole["lines"], 6, "{whole}");
        assert_eq!(whole["draft"], false, "{whole}");
        assert_eq!(whole["digest"], digest(COMBAT_SOURCE.as_bytes()), "{whole}");
        assert!(whole.get("next_line").is_none(), "{whole}");
        assert!(whole.get("stale").is_none(), "{whole}");
        let range = f.ok(
            "read_script",
            json!({"studio_id": "fake", "path": path, "start_line": 3, "end_line": 4}),
        );
        assert_eq!(range["text"], numbered(COMBAT_SOURCE, 3, 4), "{range}");
        assert_eq!(range["place"], "Game", "{range}");
        assert!(range.get("next_line").is_none(), "{range}");
    }
    let main = f.ok("read_script", json!({"path": "ServerScriptService.Main"}));
    assert_eq!(main["text"], "1→print(1)", "{main}");
    let tail = f.ok(
        "read_script",
        json!({"path": COMBAT, "start_line": 5, "end_line": 900}),
    );
    assert_eq!(tail["text"], numbered(COMBAT_SOURCE, 5, 6), "{tail}");

    // Paths and arguments that name nothing say so.
    let dotted = f.error(
        "read_script",
        json!({"path": "ServerScriptService.Tests.LIVE.Combat"}),
    );
    assert!(dotted.contains(COMBAT), "{dotted}");
    let absent = f.error(
        "read_script",
        json!({"path": "ServerScriptService/Nothing"}),
    );
    assert!(absent.starts_with("not-found:"), "{absent}");
    let twin = f.error(
        "read_script",
        json!({"path": "ServerScriptService/Tests/Twin"}),
    );
    assert!(twin.starts_with("ambiguous:"), "{twin}");
    let past = f.error("read_script", json!({"path": COMBAT, "start_line": 7}));
    assert!(past.starts_with("bad-range:"), "{past}");
    let studio = f.error("read_script", json!({"path": COMBAT, "studio_id": "other"}));
    assert!(studio.starts_with("unknown-studio:"), "{studio}");

    // D3: `find` is plain text, not a pattern.
    let load = f.ok("read_script", json!({"path": COMBAT, "find": "Load("}));
    assert_eq!(
        load["text"], "3→Loader.Load(1)\n6→\tLoader.Load(2)",
        "{load}"
    );
    assert_eq!(load["matches"], 2, "{load}");
    let plain = f.ok("read_script", json!({"path": COMBAT, "find": "a.b%c"}));
    assert_eq!(plain["text"], "4→local pattern = \"a.b%c\"", "{plain}");
    assert_eq!(plain["matches"], 1, "{plain}");
    let later = f.ok(
        "read_script",
        json!({"path": COMBAT, "find": "Load(", "start_line": 4}),
    );
    assert_eq!(later["text"], "6→\tLoader.Load(2)", "{later}");
    let none = f.ok("read_script", json!({"path": COMBAT, "find": "Absent"}));
    assert_eq!(
        (&none["text"], &none["matches"]),
        (&json!(""), &json!(0)),
        "{none}"
    );

    // D4: an open draft is what the editor shows, and the result says it is one. The digest
    // stays the stored source's.
    let shown = f.ok(
        "read_script",
        json!({"path": "ServerScriptService/Tests/Draft.spec", "start_line": 1499}),
    );
    assert_eq!(shown["draft"], true, "{shown}");
    assert_eq!(shown["text"], numbered(&draft, 1499, 1500), "{shown}");
    assert_eq!(shown["lines"], 1500, "{shown}");
    assert_eq!(shown["digest"], digest(b""), "{shown}");

    // D5: pages of a long script join up, for a read and for a search.
    for find in [None, Some("long script")] {
        let (mut next, mut pages, mut joined) = (Some(1), 0, Vec::new());
        while let Some(line) = next {
            let mut args =
                json!({"path": "ServerScriptService/Tests/Long.spec", "start_line": line});
            if let Some(find) = find {
                args["find"] = json!(find);
            }
            let page = f.ok("read_script", args);
            assert!(
                page.to_string().chars().count() <= PAGE_CHARS,
                "page {pages} is too long"
            );
            joined.push(page["text"].as_str().unwrap().to_string());
            next = page.get("next_line").map(|n| n.as_u64().unwrap());
            pages += 1;
        }
        assert!(pages > 5, "{pages} pages");
        assert!(
            joined.join("\n") == numbered(&long, 1, 2000),
            "pages do not join up"
        );
    }
    // One line longer than a page is cut and named; reading goes on after it.
    let cut = f.ok(
        "read_script",
        json!({"path": "ServerScriptService/Tests/Blob"}),
    );
    assert!(
        cut.to_string().chars().count() <= PAGE_CHARS,
        "a blob line overflowed the page"
    );
    let mut next = cut["next_line"].as_u64();
    let mut clipped = cut["clipped"].as_array().cloned().unwrap_or_default();
    let mut last = cut;
    while let Some(line) = next {
        last = f.ok(
            "read_script",
            json!({"path": "ServerScriptService/Tests/Blob", "start_line": line}),
        );
        assert!(
            last.to_string().chars().count() <= PAGE_CHARS,
            "a blob line overflowed the page"
        );
        clipped.extend(last["clipped"].as_array().cloned().unwrap_or_default());
        next = last["next_line"].as_u64();
    }
    assert_eq!(clipped, vec![json!(2)]);
    assert!(
        last["text"].as_str().unwrap().ends_with("3→return blob"),
        "{}",
        last["next_line"]
    );

    // In Play the last Edit snapshot answers, labeled as the language-server tools label it.
    f.set_mode("Play");
    f.set_script(COMBAT, "source", json!("changed\n"));
    let stale = f.ok("read_script", json!({"path": COMBAT, "end_line": 1}));
    assert_eq!(stale["stale"], "play-mode-stale", "{stale}");
    assert_eq!(stale["text"], "1→--!strict", "{stale}");
    drop(broker);
}

// ---------------------------------------------------------------------------------------------
// search_scripts

#[test]
fn search_scripts_finds_text_across_a_place_by_root_with_context_and_pages() {
    if !SUPPORTED {
        println!("UNRUN|the custom luau-lsp build exists only for macOS arm64");
        return;
    }
    const BROKEN: &str = "ServerScriptService/Broken";
    let many: String = (1..=700)
        .map(|i| format!("\tcount += {i} -- \"tally\" é\n"))
        .collect();
    let blob = format!("return \"{}needle{}\"\n", "x".repeat(5_000), "y".repeat(5_000));
    let vendored = "ReplicatedStorage/Packages/_Index/signal/Signal";
    let f = Fixture::new(
        SEARCH_PLACE,
        json!([
            {"path": COMBAT, "class": "Script", "source": COMBAT_SOURCE},
            {"path": "ServerScriptService/Tests/Many", "class": "ModuleScript", "source": many},
            {"path": "ServerScriptService/Main", "class": "Script", "source": "local a = 1 | 2\nprint(a)\n",
             "editor": "local a = 1 | 2\nLoader.Load(3)\n"},
            {"path": "ServerScriptService/Blob", "class": "ModuleScript", "source": blob},
            {"path": BROKEN, "class": "Script", "source": "Loader.Load(9)\n", "not_utf8": true},
            {"path": vendored, "class": "ModuleScript", "source": "Loader.Load(4)\n"},
        ]),
    );
    let broker = f.start();

    // Several plain queries in one call: `(`, `|` and `.` stand for themselves.
    let found = f.ok(
        "search_scripts",
        json!({"place": "Game", "queries": ["Loader.Load(", " | ", "a.b%c", "Absent"]}),
    );
    let hits = json!([
        {"path": "ServerScriptService/Main", "line": 1, "text": "local a = 1 | 2", "queries": [" | "]},
        {"path": "ServerScriptService/Main", "line": 2, "text": "Loader.Load(3)", "queries": ["Loader.Load("]},
        {"path": COMBAT, "line": 3, "text": "Loader.Load(1)", "queries": ["Loader.Load("]},
        {"path": COMBAT, "line": 4, "text": "local pattern = \"a.b%c\"", "queries": ["a.b%c"]},
        {"path": COMBAT, "line": 6, "text": "\tLoader.Load(2)", "queries": ["Loader.Load("]},
    ]);
    assert_eq!(found["hits"], hits, "{found}");
    assert_eq!(
        found["queries"],
        json!([{"query": "Loader.Load(", "lines": 3}, {"query": " | ", "lines": 1},
               {"query": "a.b%c", "lines": 1}, {"query": "Absent", "lines": 0}]),
        "{found}"
    );
    // The result says what it covered: drafts, broken scripts and vendored code left out.
    assert_eq!((&found["total"], &found["searched"]), (&json!(5), &json!(4)), "{found}");
    assert_eq!(found["drafts"], json!(["ServerScriptService/Main"]), "{found}");
    assert_eq!(found["not_utf8"], json!([BROKEN]), "{found}");
    assert_eq!(found["vendored_skipped"], 1, "{found}");
    assert!(found.get("next_cursor").is_none(), "{found}");
    // A hit's path is one read_script takes.
    let read = f.ok("read_script", json!({"path": found["hits"][2]["path"], "start_line": 3, "end_line": 3}));
    assert_eq!(read["text"], "3→Loader.Load(1)", "{read}");

    // A pattern, a root, and context lines numbered as read_script numbers them.
    let pattern = f.ok(
        "search_scripts",
        json!({"studio_id": "fake", "queries": ["(?i)loader\\.(load|save)\\(\\d"], "regex": true,
               "root": "ServerScriptService/Tests", "context": 1}),
    );
    assert_eq!(
        pattern["hits"],
        json!([
            {"path": COMBAT, "line": 3, "text": "Loader.Load(1)",
             "before": "2→local Loader = require(script.Parent.Loader)",
             "after": "4→local pattern = \"a.b%c\""},
            {"path": COMBAT, "line": 6, "text": "\tLoader.Load(2)",
             "before": "5→print(\"axbzc\", pattern)", "after": ""},
        ]),
        "{pattern}"
    );
    // Vendored code is searched when asked, or when the root is inside it.
    for args in [
        json!({"queries": ["Load(4)"], "vendored": true}),
        json!({"queries": ["Load(4)"], "root": "ReplicatedStorage/Packages/_Index/signal"}),
    ] {
        let found = f.ok("search_scripts", args);
        assert_eq!(found["hits"][0]["path"], vendored, "{found}");
        assert!(found.get("vendored_skipped").is_none(), "{found}");
    }
    // A long line is cut around its match.
    let cut = f.ok("search_scripts", json!({"queries": ["needle"]}));
    let text = cut["hits"][0]["text"].as_str().unwrap();
    assert!(text.contains("needle") && text.chars().count() <= 302, "{cut}");
    assert_eq!(cut["hits"][0]["clipped"], true, "{cut}");

    // Pages stay under the size a client saves to disk, and join up.
    let (mut lines, mut cursor, mut pages) = (Vec::new(), Value::Null, 0);
    loop {
        let page = f.ok(
            "search_scripts",
            json!({"queries": ["tally"], "limit": 500, "cursor": cursor}),
        );
        assert!(page.to_string().chars().count() <= PAGE_CHARS, "page {pages} is too long");
        assert_eq!(page["total"], 700, "{}", page["total"]);
        lines.extend(page["hits"].as_array().unwrap().iter().map(|h| h["line"].as_u64().unwrap()));
        cursor = page.get("next_cursor").cloned().unwrap_or_default();
        pages += 1;
        if cursor.is_null() {
            break;
        }
    }
    assert!(pages > 2, "{pages} pages");
    assert_eq!(lines, (1..=700).collect::<Vec<u64>>());
    let few = f.ok("search_scripts", json!({"queries": ["tally"], "limit": 2, "cursor": 5}));
    assert_eq!((few["hits"].as_array().unwrap().len(), &few["next_cursor"]), (2, &json!(7)), "{few}");

    // Bad input names its cause.
    for (args, cause) in [
        (json!({"queries": ["("], "regex": true}), "bad-request:"),
        (json!({"queries": ["a\nb"]}), "bad-request:"),
        (json!({"queries": ["a"], "root": "ServerStorage"}), "not-found:"),
        (json!({"queries": ["tally"], "cursor": 700}), "bad-cursor:"),
    ] {
        let error = f.error("search_scripts", args);
        assert!(error.starts_with(cause), "{error}");
    }

    // The shell command answers the same, and Play answers from the last Edit snapshot.
    let out = Command::new(BIN)
        .env("HOME", &f.home)
        .env("ROBLOX_STUDIO_MCP", &f.wrapper)
        .arg("--root")
        .arg(&f.project)
        .args(["lsp", "query", "search", "--args", r#"{"queries":["Load(1)"]}"#])
        .output()
        .unwrap();
    let shell: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(shell["hits"][0]["path"], COMBAT, "{shell}");
    f.set_mode("Play");
    f.set_script(COMBAT, "source", json!("changed\n"));
    let stale = f.ok("search_scripts", json!({"queries": ["Load(1)"]}));
    assert_eq!((&stale["stale"], &stale["total"]), (&json!("play-mode-stale"), &json!(1)), "{stale}");
    drop(broker);
}

// ---------------------------------------------------------------------------------------------
// Output schemas

/// Reply fields that are left out when they have nothing to say.
const OPTIONAL: [&str; 9] = [
    "studio_id",
    "next_line",
    "matches",
    "clipped",
    "vendored_skipped",
    "next_cursor",
    "drafts",
    "not_utf8",
    "stale",
];

#[test]
fn script_and_language_server_replies_match_their_output_schemas() {
    if !SUPPORTED {
        println!("UNRUN|the custom luau-lsp build exists only for macOS arm64");
        return;
    }
    const LONG: &str = "ServerScriptService/Long";
    const BLOB: &str = "ServerScriptService/Blob";
    let long: String = (1..=700)
        .map(|i| format!("\tcount += {i} -- tally\n"))
        .collect();
    let f = Fixture::new(
        SCHEMA_PLACE,
        json!([
            {"path": COMBAT, "class": "Script", "source": COMBAT_SOURCE},
            {"path": LONG, "class": "ModuleScript", "source": long},
            {"path": BLOB, "class": "ModuleScript",
             "source": format!("return \"{}\"\n", "x".repeat(20_000))},
            {"path": "ReplicatedStorage/Packages/_Index/signal/Signal", "class": "ModuleScript",
             "source": "return 1\n"},
        ]),
    );
    let broker = f.start();
    let listed = mcp::list_tools(&f.project, &f.home);
    // Each reply passes its tool's schema and holds exactly the `present` optional fields.
    let check = |tool: &str, args: Value, present: &[&str]| {
        let tools = listed["tools"].as_array().unwrap();
        let schema = &tools.iter().find(|t| t["name"] == tool).unwrap()["outputSchema"];
        let reply = f.ok(tool, args.clone());
        let errors = mcp::schema_errors(schema, &reply, schema, tool);
        assert!(errors.is_empty(), "{tool} {args}: {errors:#?}");
        let held: Vec<&str> = OPTIONAL
            .into_iter()
            .filter(|name| reply.get(name).is_some())
            .collect();
        assert_eq!(held, present, "{tool} {args}");
        reply
    };

    check("read_script", json!({"path": COMBAT}), &["studio_id"]);
    check(
        "read_script",
        json!({"path": COMBAT, "find": "Load("}),
        &["studio_id", "matches"],
    );
    check("read_script", json!({"path": LONG}), &["studio_id", "next_line"]);
    check("read_script", json!({"path": BLOB}), &["studio_id", "clipped"]);
    check(
        "search_scripts",
        json!({"queries": ["Load(1)"], "vendored": true}),
        &[],
    );
    let rows = check(
        "search_scripts",
        json!({"queries": ["Load(1)", "tally"], "context": 1, "limit": 2}),
        &["vendored_skipped", "next_cursor"],
    );
    for field in ["queries", "before", "after"] {
        assert!(rows["hits"][0].get(field).is_some(), "{field}: {rows}");
    }
    let cut = check(
        "search_scripts",
        json!({"queries": ["xxx"], "vendored": true}),
        &[],
    );
    assert_eq!(cut["hits"][0]["clipped"], true, "{cut}");
    let outline = json!({"kind": "document", "path": COMBAT});
    check("lsp_symbols", outline.clone(), &[]);

    // A draft and a script that is not UTF-8.
    f.set_script(LONG, "editor", json!("return 2\n"));
    f.set_script(BLOB, "not_utf8", json!(true));
    check(
        "search_scripts",
        json!({"queries": ["Load(1)"], "vendored": true}),
        &["drafts", "not_utf8"],
    );
    check("lsp_symbols", outline, &["drafts", "not_utf8"]);

    // The last Edit snapshot, while the place plays.
    f.set_mode("Play");
    check("read_script", json!({"path": COMBAT}), &["stale"]);
    check(
        "search_scripts",
        json!({"queries": ["Load(1)"], "vendored": true}),
        &["drafts", "not_utf8", "stale"],
    );
    drop(broker);
}

// ---------------------------------------------------------------------------------------------
// edit_script

#[test]
fn edit_script_commits_pairs_once_and_refuses_ambiguous_pairs_drafts_and_play() {
    if !SUPPORTED || !rblx_harness::gates::bundled_tool("lute").is_file() {
        println!("UNRUN|needs the custom luau-lsp build (macOS arm64) and tools/bin/lute");
        return;
    }
    let f = Fixture::new(
        EDIT_PLACE,
        json!([{"path": COMBAT, "class": "Script", "source": COMBAT_SOURCE}]),
    );
    let broker = f.start();

    // D6: two pairs, one commit, and the check result of the written script.
    let edited = f.ok(
        "edit_script",
        json!({"place": "Game", "path": COMBAT_ARRAY, "pairs": [
            {"find": "Load(1)", "replace": "Load(tick())"},
            {"find": "\"a.b%c\"\n", "replace": "\"é [[%1]]\"\n"},
        ]}),
    );
    let after = COMBAT_SOURCE
        .replace("Load(1)", "Load(tick())")
        .replace("\"a.b%c\"", "\"é [[%1]]\"");
    assert_eq!(f.source(COMBAT), after);
    assert_eq!(f.commits(), 1);
    assert_eq!(edited["status"], "committed", "{edited}");
    assert_eq!(edited["path"], COMBAT, "{edited}");
    assert_eq!(edited["place"], "Game", "{edited}");
    assert_eq!(edited["digest"], digest(after.as_bytes()), "{edited}");
    assert_eq!(edited["checks"]["status"], "blocked", "{edited}");
    assert!(
        edited["checks"]["summary"].to_string().contains("BC8"),
        "{edited}"
    );

    // A pair that matches twice, or not at all, changes nothing.
    let refuse = |args: Value| {
        let error = f.error("edit_script", args);
        assert_eq!(f.source(COMBAT), after, "{error}");
        assert_eq!(f.commits(), 1, "{error}");
        error
    };
    let twice = refuse(json!({"studio_id": "fake", "path": COMBAT, "pairs": [
        {"find": "--!strict", "replace": "--!nonstrict"},
        {"find": "Loader.Load(", "replace": "Loader.Get("},
    ]}));
    assert!(twice.contains("Pair 2 matches several times"), "{twice}");
    let never = refuse(json!({"path": COMBAT, "pairs": [{"find": "Absent", "replace": ""}]}));
    assert!(never.contains("Pair 1 matches zero times"), "{never}");

    // The digest check: a script that changed since the caller read it is left alone.
    let old = digest(COMBAT_SOURCE.as_bytes());
    let changed = refuse(json!({"path": COMBAT, "expected_digest": old,
        "pairs": [{"find": "--!strict", "replace": "--!nonstrict"}]}));
    assert!(changed.contains("digest-mismatch"), "{changed}");
    let absent = refuse(json!({"path": "ServerScriptService/Nothing",
        "pairs": [{"find": "a", "replace": "b"}]}));
    assert!(absent.starts_with("not-found:"), "{absent}");

    // The draft check: an open draft blocks the write and the error names it.
    f.set_script(COMBAT, "editor", json!(format!("{after}-- draft\n")));
    let draft = refuse(json!({"path": COMBAT,
        "pairs": [{"find": "--!strict", "replace": "--!nonstrict"}]}));
    assert!(draft.contains("draft"), "{draft}");
    f.set_script(COMBAT, "editor", json!(after));

    // Stopped Edit only.
    f.set_mode("Play");
    let play = refuse(json!({"path": COMBAT,
        "pairs": [{"find": "--!strict", "replace": "--!nonstrict"}]}));
    assert!(play.starts_with("play-mode:"), "{play}");
    drop(broker);
}

// ---------------------------------------------------------------------------------------------
// The hook

/// The spill guard's answer to a PreToolUse event for one of Studio's script tools.
fn hook(dir: &Path, mcp_cmd: &str, tool: &str, input: &Value) -> Value {
    let event = json!({"hook_event_name": "PreToolUse",
        "tool_name": format!("mcp__Roblox_Studio__{tool}"), "tool_input": input});
    let mut child = Command::new(BIN)
        .current_dir(dir)
        .args(["hook", "spill-guard", "--mcp-cmd", mcp_cmd])
        .env("HOME", dir)
        .env("RBLX_HARNESS_TESTING", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
}

/// A folder and the command of a guards fake Studio in it that holds `scripts`.
fn hook_studio(scripts: Value) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("studio.json");
    fs::write(
        &state,
        json!({"place_id": 4242, "scripts": scripts, "instances": []}).to_string(),
    )
    .unwrap();
    let cmd = format!(
        "/usr/bin/python3 '{}' '{}'",
        Path::new(SOURCE)
            .join("tests/fixtures/guards/fake_studio.py")
            .display(),
        state.display()
    );
    (dir, cmd)
}

/// A Studio connector that takes requests and never answers.
fn silent_studio(dir: &Path) -> String {
    let path = dir.join("silent.sh");
    executable(&path, "#!/bin/sh\ncat > /dev/null\n");
    path.to_string_lossy().into_owned()
}

#[test]
fn hook_renames_a_short_range_name_without_approving_the_read() {
    let long: String = (1..=1500).map(|i| format!("local x{i} = {i}\n")).collect();
    let (dir, cmd) = hook_studio(json!([
        {"path": "ServerScriptService/Main", "class": "Script", "source": long},
    ]));
    let input = json!({"target_file": "game.ServerScriptService.Main", "studio_id": "fake",
        "datamodel_type": "Edit", "should_read_entire_file": false,
        "start_line_one_indexed": 5, "end_line_one_indexed": 20});
    let mut renamed = input.clone();
    let fields = renamed.as_object_mut().unwrap();
    let end = fields.remove("end_line_one_indexed").unwrap();
    fields.insert("end_line_one_indexed_inclusive".into(), end);

    // D1: the whole input comes back with the right name and with no decision, so the call
    // still goes through the user's permission rules.
    for cmd in [cmd.clone(), silent_studio(dir.path())] {
        let answer = hook(dir.path(), &cmd, "script_read", &input);
        let output = &answer["hookSpecificOutput"];
        assert_eq!(output["hookEventName"], "PreToolUse", "{answer}");
        assert_eq!(output["updatedInput"], renamed, "{answer}");
        assert!(output.get("permissionDecision").is_none(), "{answer}");
        assert!(answer.get("decision").is_none(), "{answer}");
    }

    // Claude Code sends the value of a name outside the tool's schema as text.
    let mut text = input.clone();
    text["end_line_one_indexed"] = json!("20");
    let answer = hook(dir.path(), &cmd, "script_read", &text);
    assert_eq!(answer["hookSpecificOutput"]["updatedInput"], renamed, "{answer}");

    // A call that already has the right name, or reads the whole script, is not rewritten.
    assert_eq!(hook(dir.path(), &cmd, "script_read", &renamed), json!({}));
    let mut both = renamed.clone();
    both["end_line_one_indexed"] = json!(9);
    assert_eq!(hook(dir.path(), &cmd, "script_read", &both), json!({}));
    let mut whole = input.clone();
    whole["should_read_entire_file"] = json!(true);
    let answer = hook(dir.path(), &cmd, "script_read", &whole);
    assert_eq!(
        answer["hookSpecificOutput"]["permissionDecision"], "deny",
        "{answer}"
    );
}

#[test]
fn hook_points_dotted_studio_paths_at_the_harness_script_tools() {
    let (dir, cmd) = hook_studio(json!([
        {"path": COMBAT, "class": "Script", "source": COMBAT_SOURCE},
        {"path": "ServerScriptService/Tests/Plain", "class": "Script", "source": "print(1)\n"},
        {"path": "ServerScriptService/Twin.A/B", "class": "Script", "source": "print(1)\n"},
        {"path": "ServerScriptService/Twin/A.B", "class": "Script", "source": "print(1)\n"},
    ]));
    let read = |file: &str| {
        json!({"target_file": file, "studio_id": "fake", "datamodel_type": "Edit",
               "should_read_entire_file": false, "start_line_one_indexed": 1,
               "end_line_one_indexed_inclusive": 5})
    };
    let edit = |file: &str| {
        json!({"file_path": file, "studio_id": "fake", "datamodel_type": "Edit",
               "className": "Script", "edits": [{"old_string": "", "new_string": "print(1)\n"}]})
    };
    // D7: a dotted name is refused with the harness tool and the exact path.
    for file in [
        "game.ServerScriptService.Tests.LIVE.Combat",
        "ServerScriptService.Tests.LIVE.Combat",
        COMBAT,
    ] {
        for (tool, input, route) in [
            ("script_read", read(file), "read_script"),
            ("multi_edit", edit(file), "edit_script"),
        ] {
            let answer = hook(dir.path(), &cmd, tool, &input);
            let output = &answer["hookSpecificOutput"];
            assert_eq!(
                output["permissionDecision"], "deny",
                "{tool} {file}: {answer}"
            );
            let reason = output["permissionDecisionReason"].as_str().unwrap();
            assert!(
                reason.contains(route) && reason.contains(COMBAT),
                "{reason}"
            );
        }
    }
    // Paths Studio resolves, paths nothing fits and paths two scripts fit go through, so
    // creating a script still works.
    for file in [
        "ServerScriptService.Tests.Plain",
        "ServerScriptService.Tests.New",
        "ServerScriptService.Tests.LIVE.New",
        "ServerScriptService.Twin.A.B",
    ] {
        assert_eq!(
            hook(dir.path(), &cmd, "script_read", &read(file)),
            json!({}),
            "{file}"
        );
        assert_eq!(
            hook(dir.path(), &cmd, "multi_edit", &edit(file)),
            json!({}),
            "{file}"
        );
    }
    // A Studio that does not answer lets both through before the hook's own 30 s limit.
    let silent = silent_studio(dir.path());
    let file = "ServerScriptService.Tests.LIVE.Combat";
    for (tool, input) in [("script_read", read(file)), ("multi_edit", edit(file))] {
        let start = Instant::now();
        assert_eq!(hook(dir.path(), &silent, tool, &input), json!({}), "{tool}");
        assert!(
            start.elapsed() < Duration::from_secs(25),
            "{tool} waited too long"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The spill guard's Luau program

#[test]
fn script_size_program_runs_under_lute() {
    let lute = rblx_harness::gates::bundled_tool("lute");
    if !lute.is_file() {
        println!("UNRUN|the Luau programs need tools/bin/lute");
        return;
    }
    let mock = include_str!("fixtures/studio_link/lute_driver.luau");
    let mock = &mock[..mock.find("--@PROGRAM_READ").unwrap()];
    // Read at run time, so the suite builds before the program exists.
    let source = |file: &str| {
        fs::read_to_string(Path::new(SOURCE).join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
    };
    let common = source("src/studio_link/common.luau");
    let driver = format!(
        "{mock}\nlocal function sizeProgram(RequestJson)\n{common}\n{}\nend\n{}",
        source("src/spill_lines.luau"),
        source("tests/fixtures/scripts_driver.luau"),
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
    assert!(
        out.status.success() && text.contains("SCRIPTS_OK"),
        "{text}"
    );
}
