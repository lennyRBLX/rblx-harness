//! `packages record`, `packages status` and the package states of Studio-layout `check project`
//! against a fake StudioMCP whose place, including `PackageLink` children, lives in a state file.
use rblx_harness::project_gate::{validate_report, StudioOptions};
use rblx_harness::source_digest::digest;
use rblx_harness::studio_link::content_digest;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/studio_organize"
);
const ROOTS: [&str; 8] = [
    "ReplicatedStorage/Packages",
    "ReplicatedStorage/Modules",
    "ReplicatedStorage/Types",
    "ServerScriptService/Services",
    "ServerScriptService/Modules",
    "StarterPlayer/StarterPlayerScripts/Controllers",
    "ServerScriptService/Server",
    "StarterPlayer/StarterPlayerScripts/Client",
];

struct Game {
    _dir: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

impl Game {
    fn new(place_id: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("game");
        fs::create_dir_all(&root).unwrap();
        for name in ["manifest.json", "AGENTS.md"] {
            fs::copy(Path::new(FIXTURE).join(name), root.join(name)).unwrap();
        }
        let state = dir.path().join("studio.json");
        let value =
            json!({"place_id": place_id, "scripts": [], "instances": [], "strict_parents": true});
        fs::write(&state, value.to_string()).unwrap();
        let game = Self {
            _dir: dir,
            root,
            state,
        };
        let out = game.run(&["studio", "organize", "--place", "Lobby"]);
        assert!(out.status.success(), "{}", text(&out));
        game
    }

    fn mcp_cmd(&self) -> String {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/studio_link/fake_studio.py");
        format!(
            "/usr/bin/python3 '{}' '{}'",
            script.display(),
            self.state.display()
        )
    }

    fn run(&self, args: &[&str]) -> Output {
        let cmd = self.mcp_cmd();
        let mut argv: Vec<&str> = args.to_vec();
        argv.extend(["--mcp-cmd", &cmd]);
        Command::new(env!("CARGO_BIN_EXE_harness"))
            .arg("--root")
            .arg(&self.root)
            .args(&argv)
            .env("RBLX_HARNESS_TESTING", "1")
            .output()
            .unwrap()
    }

    fn state(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.state).unwrap()).unwrap()
    }

    fn edit(&self, change: impl FnOnce(&mut Value)) {
        let mut state = self.state();
        change(&mut state);
        fs::write(&self.state, state.to_string()).unwrap();
    }

    /// Gives each root a PackageLink: ids 101..108, all at `version`.
    fn link_all(&self, version: u64) {
        self.edit(|state| {
            let instances = state["instances"].as_array_mut().unwrap();
            for (i, root) in ROOTS.iter().enumerate() {
                instances.push(json!({"path": format!("{root}/PackageLink"), "class": "PackageLink",
                    "package_id": format!("rbxassetid://{}", 101 + i), "version": version, "attributes": {}}));
            }
        });
    }

    fn set_link(&self, root: &str, key: &str, value: Value) {
        self.edit(|state| {
            for node in state["instances"].as_array_mut().unwrap() {
                if node["path"] == format!("{root}/PackageLink") {
                    node[key] = value.clone();
                }
            }
        });
    }

    fn manifest(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.root.join("manifest.json")).unwrap()).unwrap()
    }

    fn calls(&self, prefix: &str) -> usize {
        self.state()["calls"].as_array().map_or(0, |c| {
            c.iter()
                .filter(|c| c.as_str().unwrap().starts_with(prefix))
                .count()
        })
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn expected_digest(state: &Value, root: &str) -> String {
    let pairs: Vec<(String, String)> = state["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| {
            let p = s["path"].as_str().unwrap();
            p == root || p.starts_with(&format!("{root}/"))
        })
        .map(|s| {
            (
                s["path"].as_str().unwrap().to_string(),
                digest(s["source"].as_str().unwrap().as_bytes()),
            )
        })
        .collect();
    content_digest(&pairs)
}

#[test]
fn packages_record_writes_ids_versions_and_digests_into_the_manifest() {
    let game = Game::new(1001);
    let before = game.manifest();

    // No PackageLink yet: every root prints the conversion step and nothing is written.
    let out = game.run(&["packages", "record", "--place", "Lobby"]);
    let log = text(&out);
    assert_eq!(out.status.code(), Some(2), "{log}");
    assert_eq!(log.matches("|MISSING|").count(), 8, "{log}");
    assert!(log.contains("packages-step|Lobby|ReplicatedStorage.Packages|In Studio, right-click ReplicatedStorage.Packages → Convert to Package"), "{log}");
    assert_eq!(game.manifest(), before, "nothing recorded");

    game.link_all(3);
    let probes = game.calls("packages:");
    let out = game.run(&["packages", "record", "--place", "Lobby"]);
    let log = text(&out);
    assert!(out.status.success(), "{log}");
    assert_eq!(game.calls("packages:"), probes + 1, "one probe per place");
    assert!(
        log.contains("packages-record|Lobby|DONE|recorded=8|failed=0"),
        "{log}"
    );
    let manifest = game.manifest();
    let state = game.state();
    for (i, root) in ROOTS.iter().enumerate() {
        let entry = &manifest["packages"][root.replace('/', ".")];
        assert_eq!(
            entry,
            &json!({"id": 101 + i, "version": 3, "digest": expected_digest(&state, root)}),
            "{root}"
        );
    }
    let services = &manifest["packages"]["ServerScriptService.Services"]["digest"];
    assert_ne!(services, &json!(digest(b"")), "Services holds scripts");
    for key in [
        "assets",
        "controllers",
        "gameplay",
        "harness",
        "places",
        "schema",
        "services",
    ] {
        assert_eq!(manifest[key], before[key], "{key} preserved");
    }
    assert_eq!(manifest["schema"], 1);
    assert!(!log.contains("source"), "no script text in output");

    let again = game.run(&["packages", "record", "--place", "Lobby"]);
    assert!(
        text(&again).contains("recorded=0|failed=0"),
        "{}",
        text(&again)
    );

    // A new published version is recorded; an unpublished edit is refused.
    game.set_link("ServerScriptService/Server", "version", json!(4));
    game.edit(|state| {
        for s in state["scripts"].as_array_mut().unwrap() {
            if s["path"] == "ServerScriptService/Services/Combat" {
                s["source"] = json!("return {}\n");
            }
        }
    });
    let out = game.run(&["packages", "record", "--place", "Lobby"]);
    let log = text(&out);
    assert_eq!(out.status.code(), Some(2), "{log}");
    assert!(
        log.contains("ServerScriptService.Server|RECORDED|id=107|version=4"),
        "{log}"
    );
    assert!(
        log.contains("ServerScriptService.Services|REFUSED|changed:"),
        "{log}"
    );
    let manifest = game.manifest();
    assert_eq!(
        manifest["packages"]["ServerScriptService.Server"]["version"],
        4
    );
    assert_eq!(
        manifest["packages"]["ServerScriptService.Services"]["digest"],
        *services
    );

    // A different PackageId needs --replace-id.
    game.set_link(
        "ReplicatedStorage/Types",
        "package_id",
        json!("rbxassetid://999"),
    );
    let log = text(&game.run(&["packages", "record", "--place", "Lobby"]));
    assert!(
        log.contains("ReplicatedStorage.Types|REFUSED|foreign:"),
        "{log}"
    );
    let log = text(&game.run(&["packages", "record", "--place", "Lobby", "--replace-id"]));
    assert!(
        log.contains("ReplicatedStorage.Types|RECORDED|id=999"),
        "{log}"
    );

    let out = game.run(&["packages", "record", "--place", "Match"]);
    assert!(
        text(&out).contains("packages-record|Match|REFUSED|no-studio"),
        "{}",
        text(&out)
    );
}

#[test]
fn packages_status_reports_each_state_and_check_project_flags_missing_and_behind() {
    let game = Game::new(1001);
    game.link_all(3);
    let out = game.run(&["packages", "record", "--place", "Lobby"]);
    assert!(out.status.success(), "{}", text(&out));

    let out = game.run(&["packages", "status"]);
    let log = text(&out);
    assert!(out.status.success(), "{log}");
    assert_eq!(log.matches("|current|").count(), 8, "{log}");
    assert!(
        log.contains("packages-status|Match|NOT-CHECKED|place 1002 is not open in Studio"),
        "{log}"
    );

    // missing, behind, changed, foreign, place code and ahead, one root each.
    game.edit(|state| {
        let instances = state["instances"].as_array_mut().unwrap();
        instances.retain(|i| i["path"] != "ReplicatedStorage/Modules/PackageLink");
        instances.push(
            json!({"path": "ReplicatedStorage/Packages/Lobby", "class": "Folder",
            "attributes": {"HarnessPlace": "Lobby"}}),
        );
        state["scripts"].as_array_mut().unwrap().push(json!({
            "path": "StarterPlayer/StarterPlayerScripts/Controllers/Movement",
            "class": "ModuleScript", "source": "return {}\n"}));
        for s in state["scripts"].as_array_mut().unwrap() {
            if s["path"] == "ServerScriptService/Services/Combat" {
                s["source"] = json!("return { edited = true }\n");
            }
        }
    });
    game.set_link("ReplicatedStorage/Types", "version", json!(2));
    game.set_link(
        "ServerScriptService/Modules",
        "package_id",
        json!("rbxassetid://999"),
    );
    game.set_link(
        "StarterPlayer/StarterPlayerScripts/Client",
        "version",
        json!(5),
    );

    let out = game.run(&["packages", "status", "--place", "Lobby"]);
    let log = text(&out);
    assert_eq!(out.status.code(), Some(2), "{log}");
    for line in [
        "packages-status|Lobby|ReplicatedStorage.Modules|missing|id=-|version=-|no PackageLink at the root",
        "packages-status|Lobby|ReplicatedStorage.Types|behind|id=103|version=2|",
        "packages-status|Lobby|ServerScriptService.Services|changed|id=104|version=3|",
        "packages-status|Lobby|ServerScriptService.Modules|foreign|id=999|version=3|PackageId 999, but manifest.json records 105",
        "packages-status|Lobby|ReplicatedStorage.Packages|place-code-in-package|id=101|version=3|place-specific code under the root: ReplicatedStorage/Packages/Lobby",
        "packages-status|Lobby|StarterPlayer.StarterPlayerScripts.Controllers|changed,place-code-in-package|id=106|",
        "packages-status|Lobby|StarterPlayer.StarterPlayerScripts.Client|ahead|id=108|version=5|",
        "packages-status|Lobby|ServerScriptService.Server|current|id=107|version=3|",
    ] {
        assert!(log.contains(line), "{line}\n{log}");
    }
    assert!(log.contains("packages-step|Lobby|ReplicatedStorage.Modules|In Studio, delete the unlinked ReplicatedStorage.Modules, then insert package 102 from the Toolbox"), "{log}");
    assert!(log.contains("packages-step|Lobby|ReplicatedStorage.Types|Reopen Lobby in Studio so AutoUpdate applies"), "{log}");
    assert!(log.contains("packages-step|Lobby|ServerScriptService.Services|When checks pass, right-click ServerScriptService.Services → Publish to Package"), "{log}");
    assert!(!log.contains("NOT-CHECKED"), "--place selects one place");

    let mut manifest = game.manifest();
    manifest["layout"] = json!("studio");
    fs::write(game.root.join("manifest.json"), manifest.to_string()).unwrap();
    let home = tempfile::tempdir().unwrap();
    let options = StudioOptions {
        studio_id: None,
        mcp_cmd: Some(game.mcp_cmd()),
        home: Some(home.path().to_path_buf()),
    };
    let (errors, notes) = validate_report(&game.root, &options);
    let packages: Vec<&String> = errors
        .iter()
        .filter(|e| e.starts_with("packages Lobby:"))
        .collect();
    let flagged = |root: &str, state: &str| {
        packages
            .iter()
            .any(|e| e.starts_with(&format!("packages Lobby: {root} is {state}")))
    };
    assert!(
        flagged("ReplicatedStorage.Modules", "missing"),
        "{packages:?}"
    );
    assert!(flagged("ReplicatedStorage.Types", "behind"), "{packages:?}");
    assert!(
        flagged("ServerScriptService.Modules", "foreign"),
        "{packages:?}"
    );
    assert!(
        flagged("ReplicatedStorage.Packages", "place-code-in-package"),
        "{packages:?}"
    );
    assert_eq!(packages.len(), 5, "{packages:?}");
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("packages Lobby: ServerScriptService.Services is changed")),
        "{notes:?}"
    );
    assert!(
        notes.iter().any(|n| n.starts_with("studio:Match|SKIPPED")),
        "{notes:?}"
    );
}

#[test]
fn check_project_without_recorded_packages_prints_no_package_note() {
    let game = Game::new(1001);
    let mut manifest = game.manifest();
    manifest["layout"] = json!("studio");
    fs::write(game.root.join("manifest.json"), manifest.to_string()).unwrap();
    let home = tempfile::tempdir().unwrap();
    let options = StudioOptions {
        studio_id: None,
        mcp_cmd: Some(game.mcp_cmd()),
        home: Some(home.path().to_path_buf()),
    };
    let probes = game.calls("packages:");
    let (errors, notes) = validate_report(&game.root, &options);
    assert!(
        !errors.iter().any(|e| e.starts_with("packages")),
        "{errors:?}"
    );
    assert!(!notes.iter().any(|n| n.starts_with("packages")), "{notes:?}");
    assert_eq!(game.calls("packages:"), probes, "no probe without records");
}

fn tagged(state: &Value) -> Vec<(String, String)> {
    state["instances"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| {
            let tag = i["attributes"]["HarnessPackage"].as_str()?;
            Some((tag.to_string(), i["path"].as_str().unwrap().to_string()))
        })
        .collect()
}

#[test]
fn packages_push_jest_sends_one_set_and_packages_remove_takes_it_back() {
    let game = Game::new(1001);
    let studio = ["--studio-id", "fake"];
    let run = |args: &[&str]| {
        let out = game.run(&[&["packages"], args, &studio].concat());
        (out.status.code(), text(&out))
    };
    let before = tagged(&game.state()).len();
    let (code, log) = run(&["push", "Jest"]);
    assert_eq!(code, Some(0), "{log}");
    let packages = "ReplicatedStorage/Packages";
    let set = [
        ("_Index", format!("{packages}/_Index")),
        ("jest", format!("{packages}/jest")),
        ("JestGlobals", format!("{packages}/JestGlobals")),
        ("jest.config", format!("{packages}/jest.config")),
        ("TestSupport", "ReplicatedStorage/TestSupport".to_string()),
    ];
    let expected: Vec<(String, String)> =
        set.iter().map(|(n, p)| (n.to_string(), p.clone())).collect();
    assert_eq!(tagged(&game.state())[before..], expected, "{log}");
    assert_eq!(log.matches("packages-push|PUSHED|").count(), 5, "{log}");
    let (code, log) = run(&["push", "Jest", "--parent", "ReplicatedStorage"]);
    assert_ne!(code, Some(0));
    assert!(log.contains("--parent applies to one package, not a set"), "{log}");

    // A second TestSupport makes the bare name ambiguous; the set still names its own copy.
    let (code, log) = run(&["push", "TestSupport", "--parent", "ServerScriptService"]);
    assert_eq!(code, Some(0), "{log}");
    let (code, log) = run(&["remove", "TestSupport"]);
    assert_eq!(code, Some(2), "{log}");
    assert!(
        log.contains("pass --parent: ReplicatedStorage.TestSupport, ServerScriptService.TestSupport"),
        "{log}"
    );
    let (code, log) = run(&["remove", "Jest"]);
    assert_eq!(code, Some(0), "{log}");
    assert_eq!(log.matches("packages-remove|REMOVED|").count(), 5, "{log}");
    assert_eq!(game.calls("remove"), 2, "one call per request");
    assert_eq!(
        tagged(&game.state())[before..],
        [("TestSupport".to_string(), "ServerScriptService/TestSupport".to_string())]
    );
    let (code, log) = run(&["remove", "TestSupport", "--parent", "ServerScriptService"]);
    assert_eq!(code, Some(0), "{log}");
    assert!(
        log.contains("packages-remove|REMOVED|TestSupport|ServerScriptService.TestSupport|scripts=1"),
        "{log}"
    );

    // Nothing left to remove is a failure, and an untagged instance is refused.
    let (code, log) = run(&["remove", "TestSupport"]);
    assert_eq!(code, Some(2), "{log}");
    assert!(log.contains("packages-remove|MISSING|TestSupport"), "{log}");
    game.edit(|state| {
        state["instances"].as_array_mut().unwrap().push(
            json!({"path": "ReplicatedStorage/TestSupport", "class": "Folder", "attributes": {}}),
        );
    });
    let (code, log) = run(&["remove", "TestSupport"]);
    assert_eq!(code, Some(2), "{log}");
    assert!(
        log.contains("packages-remove|FAILED|ReplicatedStorage.TestSupport does not carry"),
        "{log}"
    );
    let (code, _) = run(&["remove"]);
    assert_eq!(code, Some(2), "a name or --all is required");
}

/// Runs one connector call against the mock place in `transfer_place.luau`.
struct LutePlace {
    lute: PathBuf,
    /// The connector call already holds a recording, as in Studio.
    busy: bool,
    output: String,
}

impl rblx_harness::transfer::Transport for LutePlace {
    fn execute(&mut self, code: &str) -> anyhow::Result<String> {
        let dir = tempfile::tempdir()?;
        let script = dir.path().join("place.luau");
        let place = include_str!("fixtures/transfer_place.luau").replace("--@CODE", code);
        fs::write(&script, format!("local BUSY = {}\n{place}", self.busy))?;
        let out = Command::new(&self.lute).arg("run").arg(&script).output()?;
        self.output = text(&out);
        assert!(out.status.success(), "{}", self.output);
        Ok(self.output.lines().next().unwrap().to_string())
    }
}

#[test]
fn packages_remove_unparents_only_tagged_roots_in_one_change() {
    use rblx_harness::transfer::{remove, RemoveTarget};
    let lute = rblx_harness::gates::bundled_tool("lute");
    if !lute.is_file() {
        println!("UNRUN|requires tools/bin/lute");
        return;
    }
    let mut place = LutePlace { lute, busy: false, output: String::new() };
    let target = |name: &str, parent: &str, exact: bool| RemoveTarget {
        name: name.into(),
        parent: parent.split('/').map(str::to_string).collect(),
        exact,
    };
    let left = |output: &str| -> Vec<String> {
        output.lines().filter_map(|l| l.strip_prefix("LEFT|")).map(str::to_string).collect()
    };
    let packages = "ReplicatedStorage/Packages";

    let set = [
        target("_Index", packages, true),
        target("jest", packages, true),
        target("JestGlobals", packages, true),
        target("jest.config", packages, true),
        target("TestSupport", "ReplicatedStorage", true),
    ];
    let result = remove(&mut place, &set, false).unwrap();
    assert_eq!(result["removed"][0], json!({"name": "_Index", "path": "ReplicatedStorage.Packages._Index", "scripts": 1}));
    assert_eq!(result["removed"].as_array().unwrap().len(), 4);
    assert_eq!(result["missing"], json!(["jest.config"]));
    assert_eq!(
        left(&place.output),
        [
            "ReplicatedStorage.Packages",
            "ReplicatedStorage.Packages.Shop",
            "ReplicatedStorage.Packages.Signal",
            "ServerScriptService.Tests",
            "ServerScriptService.Tests.TestSupport",
            "ServerScriptService.Tests.TestSupport.Codec",
            "ServerStorage.before",
            "ServerStorage.before.Signal",
        ]
    );
    assert!(place.output.contains("RECORDINGS|began HarnessPackageRemove,committed"));

    // Inside a connector call TryBeginRecording returns nil and the call's recording holds.
    place.busy = true;
    let result = remove(&mut place, &[target("Signal", packages, false)], false).unwrap();
    assert_eq!(result["removed"].as_array().unwrap().len(), 1, "a backup copy does not count");
    assert!(!left(&place.output).contains(&"ReplicatedStorage.Packages.Signal".to_string()));
    let result = remove(&mut place, &[], true).unwrap();
    assert_eq!(result["removed"].as_array().unwrap().len(), 6, "{result}");
    assert_eq!(
        left(&place.output),
        [
            "ReplicatedStorage.Packages",
            "ReplicatedStorage.Packages.Shop",
            "ServerScriptService.Tests",
            "ServerStorage.before",
            "ServerStorage.before.Signal",
        ]
    );

    // A refusal removes nothing, the tagged part of the request included.
    for (targets, cause) in [
        (vec![target("jest", packages, true), target("Shop", packages, true)],
         "ReplicatedStorage.Packages.Shop does not carry"),
        (vec![target("TestSupport", "ReplicatedStorage", false)], "pass --parent: "),
    ] {
        let error = remove(&mut place, &targets, false).unwrap_err().to_string();
        assert!(error.contains(cause), "{error}");
        assert_eq!(left(&place.output).len(), 15, "{}", place.output);
    }
}
