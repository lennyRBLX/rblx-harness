#[path = "support/git.rs"]
mod git;
#[path = "support/mcp.rs"]
mod mcp;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};

fn run(home: &Path, root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_harness"))
        .env("HOME", home)
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .expect("launch harness")
}

fn text(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("UTF-8 output")
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        text(output),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn api_access_evidence_preserves_restrictions() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cache = home.join(".cache/harness");
    fs::create_dir_all(&cache).unwrap();
    let dump = json!({"Version": 1, "Enums": [], "Classes": [
        {"Name": "Base", "Superclass": "<<<ROOT>>>", "Tags": ["NotCreatable"], "Members": [
            {"Name": "Secret", "MemberType": "Property", "ThreadSafety": "ReadSafe",
             "Security": {"Read": "None", "Write": "PluginSecurity"},
             "Capabilities": {"Read": ["Basic"], "Write": ["StudioPlugin"]}, "Tags": ["ReadOnly"]},
            {"Name": "Unknown", "MemberType": "Property"},
            {"Name": "Locked", "MemberType": "Property", "Security": {"Read": "None", "Write": "None"}, "Tags": ["NotScriptable"]}
        ]},
        {"Name": "Child", "Superclass": "Base", "Members": []}
    ]});
    for args in [
        vec!["api", "access", "Child.Secret"],
        vec![
            "api",
            "batch",
            "inventory",
            "Base",
            "access",
            "Child:Secret",
        ],
    ] {
        let output = run(home, tmp.path(), &args);
        assert_eq!(output.status.code(), Some(3));
        assert!(text(&output).contains("harness api --sync"));
    }
    assert_eq!(
        run(home, tmp.path(), &["api", "describe", "Base.Secret"])
            .status
            .code(),
        Some(2)
    );
    fs::write(cache.join("API-Dump.json"), dump.to_string()).unwrap();
    let batch = run(
        home,
        tmp.path(),
        &["api", "batch", "access", "Child", "inventory", "Base", "--json"],
    );
    success(&batch);
    let batch: Value = serde_json::from_slice(&batch.stdout).unwrap();
    assert_eq!(batch["results"][0]["verb"], "access");
    assert_eq!(batch["results"][1]["verb"], "inventory");

    let lookup = |member: &str| {
        let result = mcp::call(
            tmp.path(),
            home,
            "api_access",
            json!({"class_name":"Child", "member":member, "context":true}),
        );
        assert_ne!(result["isError"], true, "{result}");
        result["structuredContent"]["records"]
            .as_array()
            .unwrap()
            .to_owned()
    };
    let records = lookup("Secret");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0]["record"], "class-context");
    assert_eq!(records[0]["classes"][1]["name"], "Base");
    let member = &records[1];
    assert_eq!(member["schema"], "roblox-evidence-v1");
    assert_eq!(member["requested_class"], "Child");
    assert_eq!(member["declaring_class"], "Base");
    assert_eq!(member["operations"]["read"]["security"], "None");
    assert_eq!(
        member["operations"]["read"]["contexts"]["game-server"],
        "unknown"
    );
    assert_eq!(member["operations"]["write"]["security"], "PluginSecurity");
    assert_eq!(
        member["operations"]["write"]["capabilities"],
        json!(["StudioPlugin"])
    );
    assert_eq!(
        member["operations"]["write"]["contexts"]["game-client"],
        "denied"
    );
    assert_eq!(
        member["operations"]["write"]["contexts"]["studio-plugin"],
        "unknown"
    );
    assert_eq!(
        member["operations"]["write"]["ordinary_game_denial_basis"],
        json!(["ReadOnly", "requires PluginSecurity"])
    );
    assert_eq!(member["runtime"]["replication"], "unknown");
    assert_eq!(member["documentation"]["status"], "missing");

    let unknown = lookup("Unknown");
    assert_eq!(unknown[1]["operations"]["read"]["security"], "unknown");
    assert_eq!(
        unknown[1]["operations"]["read"]["contexts"]["game-server"],
        "unknown"
    );
    let locked = lookup("Locked");
    assert_eq!(
        locked[1]["operations"]["read"]["contexts"]["game-server"],
        "denied"
    );
    assert_eq!(
        locked[1]["operations"]["read"]["ordinary_game_denial_basis"],
        json!(["NotScriptable"])
    );
    let missing = lookup("Missing");
    assert_eq!(missing[1]["record"], "miss");
}

/// Writes a small API dump and Creator Docs cache under `home` and returns the cache folder.
fn corpus(home: &Path) -> PathBuf {
    let cache = home.join(".cache/harness");
    let content = cache.join("creator-docs/content/en-us");
    let open = json!({"Read": "None", "Write": "None"});
    let float = json!({"Category": "Primitive", "Name": "float"});
    let dump = json!({"Version": 1,
        "Enums": [
            {"Name": "HumanoidStateType", "Items": [{"Name": "Jumping", "Value": 3}, {"Name": "Running", "Value": 8}]},
            {"Name": "HumanoidHealthDisplayType", "Items": [
                {"Name": "DisplayWhenDamaged", "Value": 0},
                {"Name": "HealthAlwaysOn", "Value": 1, "Tags": ["Deprecated"]}]}
        ],
        "Classes": [
            {"Name": "Instance", "Superclass": "<<<ROOT>>>", "Tags": ["NotCreatable"], "Members": [
                {"Name": "Name", "MemberType": "Property", "ThreadSafety": "ReadSafe", "Security": open,
                 "ValueType": {"Category": "Primitive", "Name": "string"}}]},
            {"Name": "Humanoid", "Superclass": "Instance", "Members": [
                {"Name": "Health", "MemberType": "Property", "ThreadSafety": "ReadSafe", "Security": open,
                 "Capabilities": {"Read": ["AvatarBehavior"], "Write": ["AvatarBehavior"]},
                 "Tags": ["NotReplicated"], "ValueType": float},
                {"Name": "MaxHealth", "MemberType": "Property", "ThreadSafety": "ReadSafe", "Security": open, "ValueType": float},
                {"Name": "Locked", "MemberType": "Property", "ThreadSafety": "ReadSafe", "ValueType": float,
                 "Security": {"Read": "None", "Write": "PluginSecurity"}},
                {"Name": "MoveTo", "MemberType": "Function", "ThreadSafety": "Unsafe", "Security": "None",
                 "Parameters": [
                     {"Name": "location", "Type": {"Category": "DataType", "Name": "Vector3"}},
                     {"Name": "part", "Type": {"Category": "Class", "Name": "Instance"}, "Default": "nil"}],
                 "ReturnType": {"Category": "Primitive", "Name": "null"}},
                {"Name": "Hidden", "MemberType": "Function", "ThreadSafety": "Unsafe",
                 "Security": "RobloxScriptSecurity", "Parameters": [],
                 "ReturnType": {"Category": "Primitive", "Name": "null"}}]}
        ]});
    for (path, body) in [
        (
            "reference/engine/STUDIO_VERSION",
            "0.750.0.7502041\nversion-1c723b482cbb4ba4",
        ),
        (
            "reference/engine/classes/Humanoid.yaml",
            "name: Humanoid\ntype: class\nsummary: |\n  Gives a model the behavior of a character.\nproperties:\n  - name: Humanoid.Health\n    summary: |\n      The current health.\n    description: |\n      Zero kills the character.\n    type: float\n    deprecation_message: ''\n  - name: Humanoid.MaxHealth\n    summary: |\n      The most health.\n    type: float\nmethods:\n  - name: Humanoid:MoveTo\n    summary: |\n      Walks to a point.\n    description: |\n      The walk times out after 8 seconds.\n    parameters:\n      - name: location\n        type: Vector3\n        default:\n        summary: |\n          The point to walk to.\n    returns:\n      - type: ()\n        summary: ''\n",
        ),
        (
            "reference/engine/libraries/task.yaml",
            "name: task\ntype: library\nfunctions:\n  - name: task.wait\n    summary: |\n      Yields the current thread.\n    parameters:\n      - name: duration\n        type: number\n        default: 0\n    returns:\n      - type: number\n",
        ),
        (
            "physics/network-ownership.md",
            "---\ntitle: Network ownership\ndescription: Who simulates a part.\n---\n\nEach part has an owner.\n\n## Set the owner\n\nCall `SetNetworkOwner()` on the server to give a player\nnetwork ownership of a part.\n",
        ),
        ("physics/units.md", "---\ntitle: Units\n---\n\nA stud is 28 cm.\n"),
    ] {
        let path = content.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }
    fs::write(
        cache.join("docs_index.json"),
        json!([
            {"path": "physics/network-ownership.md", "title": "Network ownership", "description": ""},
            {"path": "physics/units.md", "title": "Units", "description": ""}
        ])
        .to_string(),
    )
    .unwrap();
    fs::write(cache.join("API-Dump.json"), dump.to_string()).unwrap();
    cache
}

const VERBS: [&str; 9] = [
    "access", "inventory", "behavior", "batch", "doc", "docs", "find", "enum", "class",
];

#[test]
fn api_help_lists_each_verb_with_an_example() {
    let tmp = tempfile::tempdir().unwrap();
    let api = |args: &[&str]| run(tmp.path(), tmp.path(), &[&["api"], args].concat());
    let help = api(&["--help"]);
    success(&help);
    for verb in VERBS {
        assert!(text(&help).contains(&format!("  harness api {verb} <")), "{verb}");
        assert!(text(&help).contains(&format!("e.g. harness api {verb} ")), "{verb}");
        for args in [vec![verb, "--help"], vec![verb, "-h"], vec![verb, "Humanoid", "--help"]] {
            let out = api(&args);
            success(&out);
            assert!(text(&out).starts_with(&format!("Usage:\n  harness api {verb} ")), "{}", text(&out));
        }
        // Without a query, or with a flag it does not take, a verb prints its usage.
        for args in [vec![verb], vec![verb, "Humanoid", "--limit"]] {
            let out = api(&args);
            assert_eq!(out.status.code(), Some(2), "{args:?}");
            assert!(text(&out).starts_with("Usage:"), "{args:?}: {}", text(&out));
        }
    }
    success(&api(&["--sync", "--help"]));
    assert!(!tmp.path().join(".cache").exists());
    corpus(tmp.path());
    for verb in [
        "instance", "services", "enumitems", "library", "ops", "code", "sample", "props",
    ] {
        assert!(!text(&help).contains(&format!("harness api {verb} ")), "{verb}");
        let out = api(&[verb, "Humanoid"]);
        assert_eq!(out.status.code(), Some(2), "{verb}");
        assert!(text(&out).contains("unknown verb"), "{verb}: {}", text(&out));
    }
}

#[test]
fn api_lookups_print_short_rows_and_the_source_last() {
    let tmp = tempfile::tempdir().unwrap();
    corpus(tmp.path());
    let api = |args: &[&str]| run(tmp.path(), tmp.path(), &[&["api"], args].concat());
    for (args, first) in [
        (vec!["access", "Humanoid"], "Humanoid|Instance|void|Gives a model the behavior of a character.; house: "),
        (vec!["inventory", "Humanoid"], "Humanoid.Health|float|read None, write None|ReadSafe|NotReplicated|"),
        (vec!["behavior", "Workspace.Gravity"], "workspace-gravity|Gravity controls"),
        (vec!["batch", "access", "Humanoid.MoveTo", "behavior", "physics"],
         "Humanoid:MoveTo(location: Vector3, part: Instance = nil)|void|call None|Unsafe|void|void\n"),
        (vec!["class", "Humanoid"], "Humanoid|Instance|void|"),
        (vec!["enum", "HumanoidStateType"], "Enum.HumanoidStateType|Enum|void|void\nEnum.HumanoidStateType.Jumping|3|void|void\n"),
    ] {
        let out = api(&args);
        success(&out);
        let printed = text(&out);
        assert!(printed.starts_with(first), "{args:?}: {printed}");
        assert_eq!(printed.matches("source|").count(), 1, "{args:?}: {printed}");
        assert!(printed.lines().last().unwrap().starts_with("source|synced unknown|unknown: no sync date|"), "{printed}");
    }
    let inventory = text(&api(&["inventory", "Humanoid"]));
    assert!(inventory.contains("\nHumanoid.Locked|float|read None, write denied in game code (requires PluginSecurity)|"), "{inventory}");
    assert!(inventory.contains("\nInstance.Name|string|"), "{inventory}");
    assert_eq!(inventory.matches("not proof").count(), 1, "{inventory}");
    // `class` leaves out what game code cannot read unless asked.
    assert!(!text(&api(&["class", "Humanoid"])).contains("Hidden"));
    assert!(text(&api(&["class", "Humanoid", "--all"]))
        .contains("Humanoid:Hidden()|void|call denied in game code (requires RobloxScriptSecurity)|"));

    // --json keeps the records: JSON lines, and one document for a batch.
    let lines = text(&api(&["inventory", "Humanoid", "--json"]));
    let records: Vec<Value> = lines.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(records[0]["record"], "class-context");
    assert_eq!(records[1]["member"], "Health");
    assert_eq!(records[1]["operations"]["read"]["contexts"]["game-server"], "unknown");
    let behavior = api(&["behavior", "Workspace.Gravity", "--json"]);
    let behavior: Value = serde_json::from_slice(&behavior.stdout).unwrap();
    assert_eq!(behavior["id"], "workspace-gravity");
    assert_eq!(behavior["provenance"]["freshness"], "unknown");
}

#[test]
fn api_doc_prints_named_members_and_docs_give_page_and_line() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = corpus(tmp.path());
    let api = |args: &[&str]| run(tmp.path(), tmp.path(), &[&["api"], args].concat());
    let out = api(&["doc", "Humanoid.MoveTo", "task.wait"]);
    success(&out);
    let printed = text(&out);
    assert!(
        printed.starts_with("Humanoid:MoveTo(location: Vector3) -> ()\nreference/engine/classes/Humanoid.yaml:18\n\nWalks to a point.\n\nThe walk times out after 8 seconds.\n\nParameters:\n- location: The point to walk to.\n"),
        "{printed}"
    );
    assert!(printed.contains("\ntask.wait(duration: number = 0) -> number\nreference/engine/libraries/task.yaml:4\n"), "{printed}");
    assert!(!printed.contains("current health"), "{printed}");
    // A page, one heading of it, and a page too long to print whole.
    assert!(text(&api(&["doc", "physics/network-ownership.md"])).contains("Each part has an owner."));
    let section = text(&api(&["doc", "physics/network-ownership.md#Set the owner"]));
    assert!(section.starts_with("## Set the owner\n") && !section.contains("Each part"), "{section}");
    fs::write(
        cache.join("creator-docs/content/en-us/physics/units.md"),
        format!("---\ntitle: Units\n---\n\n## Studs\n\n{}", "A stud is 28 cm.\n".repeat(1400)),
    )
    .unwrap();
    let long = text(&api(&["doc", "physics/units.md"]));
    assert!(long.contains("\nphysics/units.md:5|Studs\n") && !long.contains("28 cm"), "{long}");
    let missing = api(&["doc", "Humanoid.Health", "Humanoid.Nope"]);
    assert_eq!(missing.status.code(), Some(2));
    assert!(text(&missing).contains("The current health."), "{}", text(&missing));
    assert!(text(&missing).contains("miss|Humanoid.Nope|"), "{}", text(&missing));

    // A text search names the page, the line and the heading or member of each passage.
    let docs = api(&["docs", "network", "ownership"]);
    success(&docs);
    let rows = text(&docs);
    assert!(
        rows.contains("\nphysics/network-ownership.md:11|Set the owner|Call SetNetworkOwner() on the server to give a player network ownership of a part.\n"),
        "{rows}"
    );
    let member = text(&api(&["docs", "times out"]));
    assert!(member.starts_with("reference/engine/classes/Humanoid.yaml:22|Humanoid:MoveTo|The walk times out after 8 seconds.\n"), "{member}");
    // Without a passage that holds every word, the rarest words decide and the row says so.
    let partial = text(&api(&["docs", "how", "current", "zebra", "stud"]));
    assert!(partial.starts_with("physics/units.md:"), "{partial}");
    assert!(!partial.contains("task.yaml"), "{partial}");
    assert!(partial.contains("\nnote|no passage holds every word; the first lacks current, zebra\n"), "{partial}");
    let none = api(&["docs", "zebra"]);
    assert_eq!(none.status.code(), Some(2));
    assert!(text(&none).starts_with("miss|zebra|"), "{}", text(&none));
}

#[test]
fn api_find_lists_matching_members_and_enum_items() {
    let tmp = tempfile::tempdir().unwrap();
    corpus(tmp.path());
    let api = |args: &[&str]| run(tmp.path(), tmp.path(), &[&["api"], args].concat());
    let out = api(&["find", "health"]);
    success(&out);
    let printed = text(&out);
    let rows: Vec<&str> = printed.lines().take_while(|l| !l.starts_with("note|")).collect();
    assert_eq!(
        rows,
        [
            "Humanoid.Health|Property|NotReplicated",
            "Enum.HumanoidHealthDisplayType.HealthAlwaysOn|EnumItem|Deprecated",
            "Humanoid.MaxHealth|Property|void",
            "Enum.HumanoidHealthDisplayType|Enum|void",
        ],
        "{printed}"
    );
    // Restricted members say so, and more words narrow the match.
    assert!(text(&api(&["find", "hidden"])).starts_with("Humanoid.Hidden|Function|RobloxScriptSecurity\n"));
    assert!(text(&api(&["find", "locked"])).starts_with("Humanoid.Locked|Property|write PluginSecurity\n"));
    let narrow = text(&api(&["find", "humanoid", "max"]));
    assert!(narrow.starts_with("Humanoid.MaxHealth|Property|void\nsource|"), "{narrow}");
    assert_eq!(api(&["find", "zebra"]).status.code(), Some(2));
}

#[test]
fn api_access_takes_each_input_form_and_matches_the_tool() {
    let tmp = tempfile::tempdir().unwrap();
    corpus(tmp.path());
    let api = |args: &[&str]| run(tmp.path(), tmp.path(), &[&["api"], args].concat());
    let expected = text(&api(&["access", "Humanoid.Health"]));
    assert!(expected.starts_with("Humanoid.Health|float|read None, write None|ReadSafe|NotReplicated|"), "{expected}");
    assert!(expected.contains("house: Replicates to every client"), "{expected}");
    for form in [
        vec!["Humanoid:Health"],
        vec!["Humanoid Health"],
        vec!["Humanoid", "Health"],
    ] {
        let one = api(&[vec!["access"], form.clone()].concat());
        success(&one);
        assert_eq!(text(&one), expected, "{form:?}");
        let batch = api(&[vec!["batch", "access"], form.clone()].concat());
        success(&batch);
        assert_eq!(text(&batch), expected, "{form:?}");
    }
    // A quoted verb and query reads like two arguments; an inherited member names its class.
    assert_eq!(text(&api(&["batch", "access Humanoid.Health"])), expected);
    assert!(text(&api(&["access", "Humanoid.Name"])).starts_with("Instance.Name|string|"));

    // The JSON records are the ones the tool returns.
    let printed = text(&api(&["access", "Humanoid.Health", "--json"]));
    let printed: Vec<Value> = printed.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let tool = mcp::call(tmp.path(), tmp.path(), "api_access",
        json!({"class_name": "Humanoid", "member": "Health"}));
    assert_eq!(json!(printed), tool["structuredContent"]["records"]);
    assert!(printed[0]["house"].as_str().unwrap().contains("Replicates to every client"));
    let batch = api(&["batch", "access", "Humanoid.Health", "--json"]);
    let batch: Value = serde_json::from_slice(&batch.stdout).unwrap();
    assert_eq!(batch["results"][0]["records"][0], printed[0]);

    for (args, forms) in [
        (vec!["access", "Enum.HumanoidStateType.Jumping"], "Class, Class.Member, Class:Member or Class Member"),
        (vec!["access", "Humanoid.Health", "a.b.c"], "Class, Class.Member, Class:Member or Class Member"),
        (vec!["batch", "behavior", "physics", "access", "a.b.c"], "Class, Class.Member, Class:Member or Class Member"),
        (vec!["inventory", "Humanoid.Health"], "inventory takes one Class"),
        (vec!["batch", "Humanoid physics"], "harness api batch <access|inventory|behavior> <query>"),
    ] {
        let out = api(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(text(&out).contains(forms), "{args:?}: {}", text(&out));
    }
    for missing in ["Humanoid.Nope", "Nope"] {
        let out = api(&["access", missing]);
        assert_eq!(out.status.code(), Some(2));
        assert!(text(&out).starts_with(&format!("miss|{missing}|")), "{}", text(&out));
    }
}

#[test]
fn api_behavior_miss_names_the_topics_and_closest_docs() {
    let tmp = tempfile::tempdir().unwrap();
    corpus(tmp.path());
    let api = |args: &[&str]| run(tmp.path(), tmp.path(), &[&["api"], args].concat());
    for args in [
        vec!["behavior", "network ownership"],
        vec!["behavior", "network", "ownership"],
        vec!["batch", "behavior", "network", "ownership"],
    ] {
        let out = api(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let printed = text(&out);
        assert!(printed.starts_with("miss|network ownership|no behavior record; topics: assets,"), "{printed}");
        assert!(printed.contains("replication,"), "{printed}");
        assert!(printed.contains("\nphysics/network-ownership.md:11|Set the owner|"), "{printed}");
    }
    let miss = api(&["behavior", "network ownership", "--json"]);
    assert_eq!(miss.status.code(), Some(2));
    let miss: Value = serde_json::from_slice(&miss.stdout).unwrap();
    assert!(miss["topics"].as_array().unwrap().contains(&json!("physics")), "{miss}");
    assert_eq!(miss["docs"][0]["path"], "physics/network-ownership.md", "{miss}");
    let timing = api(&["behavior", "timing"]);
    success(&timing);
    assert!(text(&timing).starts_with("frame-step-order|Replicated CFrame changes"), "{}", text(&timing));
}

#[test]
fn api_lookups_answer_every_name_in_one_call() {
    let tmp = tempfile::tempdir().unwrap();
    corpus(tmp.path());
    let api = |args: &[&str]| run(tmp.path(), tmp.path(), &[&["api"], args].concat());
    let firsts = |args: &[&str]| -> Vec<String> {
        let out = api(args);
        success(&out);
        let cells = text(&out).lines().map(|l| l.split(['|', '(']).next().unwrap().to_owned()).collect::<Vec<_>>();
        cells.into_iter().filter(|c| c.starts_with("Humanoid")).collect()
    };
    for args in [
        vec!["access", "Humanoid.Health", "Humanoid:Locked", "Humanoid.MoveTo"],
        vec!["access", "Humanoid.Health,", "Humanoid.Locked,", "Humanoid.MoveTo"],
        vec!["access", "Humanoid", "Health", "Locked", "MoveTo"],
        vec!["batch", "access", "Humanoid.Health", "Humanoid.Locked", "Humanoid.MoveTo"],
    ] {
        assert_eq!(firsts(&args), ["Humanoid.Health", "Humanoid.Locked", "Humanoid:MoveTo"], "{args:?}");
    }
    assert_eq!(firsts(&["access", "Humanoid", "Instance"]), ["Humanoid"]);
    // One unknown name leaves the others answered.
    let partial = api(&["access", "Humanoid.Health", "Humanoid.Nope"]);
    assert_eq!(partial.status.code(), Some(2));
    assert!(text(&partial).starts_with("Humanoid.Health|"), "{}", text(&partial));
    assert!(text(&partial).contains("\nmiss|Humanoid.Nope|"), "{}", text(&partial));
    let json = text(&api(&["access", "Humanoid.Health", "Humanoid.Locked", "--json"]));
    assert!(json.contains("\"member\":\"Health\"") && json.contains("\"member\":\"Locked\""), "{json}");
}

#[test]
fn api_lookups_print_what_the_harness_holds_on_a_name() {
    let tmp = tempfile::tempdir().unwrap();
    corpus(tmp.path());
    let api = |args: &[&str]| run(tmp.path(), tmp.path(), &[&["api"], args].concat());
    // A member's house note answers a behavior query by full name and by bare name in any case.
    for name in ["Humanoid.Health", "Humanoid:Health", "Health", "health"] {
        let out = api(&["behavior", name]);
        success(&out);
        assert!(text(&out).starts_with("house|Humanoid.Health|Replicates to every client"), "{name}: {}", text(&out));
    }
    // A class names its members with notes.
    let class = text(&api(&["behavior", "Humanoid"]));
    let members = class.lines().find(|l| l.starts_with("members|Humanoid|")).unwrap();
    assert!(members.contains("Health, ") && members.contains("WalkSpeed"), "{members}");
    // A reference line that names the signal answers, though the dump lacks its class.
    let signal = api(&["behavior", "RunService.PostSimulation"]);
    success(&signal);
    assert!(text(&signal).contains("newest first"), "{}", text(&signal));
    assert!(text(&signal).starts_with("rule|rblx-writer/references/"), "{}", text(&signal));
    // Several names in one call.
    let both = text(&api(&["behavior", "Humanoid.Health", "RunService.PostSimulation"]));
    assert!(both.contains("house|Humanoid.Health|") && both.contains("newest first"), "{both}");
    let json = text(&api(&["behavior", "Humanoid.Health", "--json"]));
    let json: Value = serde_json::from_str(json.lines().next().unwrap()).unwrap();
    assert_eq!(json["record"], "notes");
    assert!(json["house"].as_str().unwrap().contains("Replicates to every client"), "{json}");

    // The docs text of a member comes after its house note.
    let doc = text(&api(&["doc", "Humanoid.Health"]));
    assert!(doc.find("\nhouse|Humanoid.Health|").unwrap() < doc.find("The current health.").unwrap(), "{doc}");

    // Plain words find entries: short rows, each with its lookup, ahead of the docs passages.
    let words = text(&api(&["behavior", "network ownership"]));
    let rows: Vec<&str> = words.lines().collect();
    let held = |row: &&str| ["house|harness api access ", "record|harness api behavior ", "rule|rblx-"]
        .iter()
        .any(|start| row.starts_with(start));
    let count = rows.iter().filter(|row| held(row)).count();
    assert!((1..=5).contains(&count), "{words}");
    assert!(rows[1..=count].iter().all(|row| held(&row)), "{words}");
    assert!(rows.iter().filter(|r| r.starts_with("house|")).all(|r| r.chars().count() < 320), "{words}");
    let docs = text(&api(&["docs", "network ownership"]));
    assert!(docs.contains("\nnote|the harness holds entries on these words: harness api behavior network ownership\n"), "{docs}");
    assert!(!docs.contains("house|"), "{docs}");
}

#[test]
fn api_access_returns_short_member_rows_and_context_on_request() {
    let tmp = tempfile::tempdir().unwrap();
    corpus(tmp.path());
    let call = |arguments: Value| mcp::call(tmp.path(), tmp.path(), "api_access", arguments);
    let records = |arguments: Value| {
        let result = call(arguments);
        assert_ne!(result["isError"], true, "{result}");
        result["structuredContent"]["records"].as_array().unwrap().to_owned()
    };
    let rows = records(json!({"class_name": "Humanoid", "members": ["Health", "MoveTo", "Locked", "Nope"]}));
    let kinds: Vec<&str> = rows.iter().map(|r| r["record"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["access", "access", "access", "miss", "source"]);
    let health = &rows[0];
    assert_eq!(health["type"], "float");
    assert_eq!(health["tags"], json!(["NotReplicated"]));
    assert_eq!(health["thread_safety"], "ReadSafe");
    assert!(health["house"].as_str().unwrap().contains("Replicates to every client"), "{health}");
    assert!(health.to_string().len() < 900, "{health}");
    assert_eq!(
        rows[1]["parameters"],
        json!([{"name": "location", "type": "Vector3"}, {"name": "part", "type": "Instance", "default": "nil"}])
    );
    assert_eq!(rows[2]["operations"]["read"], json!({"security": "None", "game_code": "unknown"}));
    assert_eq!(
        rows[2]["operations"]["write"],
        json!({"security": "PluginSecurity", "game_code": "denied", "denied_by": ["requires PluginSecurity"]})
    );
    assert_eq!(rows[3]["query"], "Humanoid.Nope");
    assert!(rows[4]["notes"][0].as_str().unwrap().contains("not proof"), "{}", rows[4]);

    // `member` and `members` join; context adds the class context and full records.
    let full = records(json!({"class_name": "Humanoid", "member": "Health", "members": ["Name"], "context": true}));
    let kinds: Vec<&str> = full.iter().map(|r| r["record"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["class-context", "access", "access"]);
    assert_eq!(full[0]["classes"][1]["name"], "Instance");
    assert_eq!(full[1]["documentation"]["status"], "available");
    assert_eq!(full[2]["declaring_class"], "Instance");
    for arguments in [
        json!({"class_name": "Humanoid"}),
        json!({"class_name": "Humanoid", "members": []}),
        json!({"class_name": "Humanoid", "members": vec!["Health"; 33]}),
    ] {
        assert_eq!(call(arguments.clone())["isError"], true, "{arguments}");
    }
}

#[test]
fn api_labels_a_sync_stale_by_studio_release_or_age() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cache = corpus(home);
    let docs = cache.join("creator-docs");
    git::init(&docs);
    git::commit_all(&docs, "docs");
    let revision = git::git(&docs, &["rev-parse", "HEAD"]).trim().to_owned();
    let dump = format!("{:x}", Sha256::digest(fs::read(cache.join("API-Dump.json")).unwrap()));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let synced = |days: u64, dump: &str| {
        let manifest = json!({"refreshed_at": now - days * 86400, "api_dump_sha256": dump,
            "creator_docs_revision": revision});
        fs::write(cache.join("corpus-refresh.json"), manifest.to_string()).unwrap();
        let out = run(home, home, &["api", "access", "Humanoid.Health", "--json"]);
        success(&out);
        let source: Value = serde_json::from_str(text(&out).lines().last().unwrap()).unwrap();
        assert_eq!(source["record"], "source");
        source
    };
    let installed = |version: &str| {
        let contents = home.join("Applications/RobloxStudio.app/Contents");
        fs::create_dir_all(&contents).unwrap();
        fs::write(
            contents.join("Info.plist"),
            format!("<plist><dict>\n\t<key>CFBundleShortVersionString</key>\n\t<string>{version}</string>\n</dict></plist>\n"),
        )
        .unwrap();
    };
    // The synced docs name release 0.750: another build of it is current at any age.
    installed("0.750.0.7502099");
    assert_eq!(synced(30, &dump)["freshness"], "fresh");
    installed("0.751.0.7511598");
    let stale = synced(0, &dump);
    assert_eq!(stale["freshness"], "stale");
    assert_eq!(stale["freshness_basis"], "Studio release 0.751 is installed, 0.750 was synced");
    let day = chrono::DateTime::from_timestamp(now as i64, 0).unwrap().format("%Y-%m-%d").to_string();
    assert_eq!(stale["synced_on"], json!(day));
    let row = text(&run(home, home, &["api", "access", "Humanoid.Health"]));
    assert!(row.contains(&format!("\nsource|synced {day}|stale: Studio release 0.751 is installed")), "{row}");
    // A dump the last sync did not write has no known release, so its age decides.
    assert_eq!(synced(6, "other")["freshness"], "fresh");
    assert_eq!(synced(8, "other")["freshness"], "stale");
}

#[test]
fn types_write_requires_studio_and_has_no_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let root = tmp.path().join("project");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&home).unwrap();
    let request = r#"[{"scope":"public","action":"create","owner":"Inventory","type_name":"Item","declaration":"export type Item = { count: number }"}]"#;
    let write = run(&home, &root, &["types", "write", "--request", request]);
    assert_eq!(write.status.code(), Some(2));
    assert_eq!(
        text(&write).trim(),
        "BLOCKED|TYPE8|types write edits Studio scripts; pass --studio-id <id>"
    );
    let cache = run(&home, &root, &["types", "cache", "verify"]);
    assert_ne!(cache.status.code(), Some(0));
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert!(!home.join(".cache/harness/type_cache").exists());
}
