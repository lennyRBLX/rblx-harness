//! `studio organize`, Studio-layout `check project` and Studio test specs against a fake
//! StudioMCP whose place lives in a state file.
use rblx_harness::project_gate::{report_lines, validate_report, StudioOptions};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/studio_organize");

struct Game {
    _dir: tempfile::TempDir,
    root: PathBuf,
    state: PathBuf,
}

impl Game {
    /// A project holding only the fixture manifest and AGENTS.md, and an empty place `place_id`.
    fn new(place_id: u64, extra: Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("game");
        fs::create_dir_all(&root).unwrap();
        for name in ["manifest.json", "AGENTS.md"] {
            fs::copy(Path::new(FIXTURE).join(name), root.join(name)).unwrap();
        }
        let state = dir.path().join("studio.json");
        let mut value = json!({"place_id": place_id, "scripts": [], "instances": [], "strict_parents": true});
        for (k, v) in extra.as_object().unwrap() {
            value[k] = v.clone();
        }
        fs::write(&state, value.to_string()).unwrap();
        Self {
            _dir: dir,
            root,
            state,
        }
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

    fn set_state(&self, key: &str, value: Value) {
        let mut state = self.state();
        state[key] = value;
        fs::write(&self.state, state.to_string()).unwrap();
    }

    fn instance(&self, path: &str) -> Option<Value> {
        let state = self.state();
        state["instances"]
            .as_array()
            .unwrap()
            .iter()
            .chain(state["scripts"].as_array().unwrap())
            .find(|i| i["path"] == path)
            .cloned()
    }

    fn calls(&self, prefix: &str) -> usize {
        self.state()["calls"]
            .as_array()
            .map_or(0, |c| c.iter().filter(|c| c.as_str().unwrap().starts_with(prefix)).count())
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn organized(game: &Game, place: &str) -> String {
    let out = game.run(&["studio", "organize", "--place", place]);
    let log = text(&out);
    assert!(out.status.success(), "{log}");
    log
}

#[test]
fn studio_organize_builds_a_new_two_place_game_from_a_schema_1_manifest() {
    let lobby = Game::new(1001, json!({}));
    let log = organized(&lobby, "Lobby");
    assert!(log.contains("organize|Lobby|COMMITTED|studio=fake|place_id=1001|folders=14|scripts=4"), "{log}");
    assert_eq!(lobby.state()["commits"], 1, "one commit per place");
    for path in [
        "ReplicatedStorage/Packages",
        "ReplicatedStorage/Modules",
        "ReplicatedStorage/Types",
        "ServerScriptService/Services",
        "ServerScriptService/Modules",
        "StarterPlayer/StarterPlayerScripts/Controllers",
    ] {
        let node = lobby.instance(path).unwrap_or_else(|| panic!("{path} absent"));
        assert_eq!(node["class"], "Folder");
        assert_eq!(node["attributes"], json!({"HarnessManaged": true}), "{path}");
    }
    for path in [
        "ServerScriptService/PlaceServices",
        "ServerScriptService/Tests",
        "StarterPlayer/StarterPlayerScripts/PlaceControllers",
        "StarterPlayer/StarterPlayerScripts/PlaceChildren/Gui",
        "StarterPlayer/StarterPlayerScripts/Tests",
    ] {
        let node = lobby.instance(path).unwrap_or_else(|| panic!("{path} absent"));
        assert_eq!(
            node["attributes"],
            json!({"HarnessManaged": true, "HarnessPlace": "Lobby"}),
            "{path}"
        );
    }
    let server = lobby.instance("ServerScriptService/Server").unwrap();
    assert_eq!(server["class"], "Script");
    assert!(server["source"].as_str().unwrap().contains("PlaceServices"));
    assert_eq!(server["attributes"], json!({"HarnessManaged": true}));
    let client = lobby.instance("StarterPlayer/StarterPlayerScripts/Client").unwrap();
    assert_eq!(client["class"], "LocalScript");
    let combat = lobby.instance("ServerScriptService/Services/Combat").unwrap();
    assert_eq!(combat["class"], "ModuleScript");
    assert!(combat["source"].as_str().unwrap().contains("function m:Start()"));
    assert!(lobby
        .instance("StarterPlayer/StarterPlayerScripts/Controllers/Camera")
        .is_some());
    assert!(lobby.instance("ServerScriptService/PlaceServices/Round").is_none(), "Match only");
    let payments = lobby.instance("ServerScriptService/Services/Payments").unwrap();
    assert_eq!(payments["class"], "Package", "harness asset replaces the frame");
    let pushes = lobby.state()["pushes"].as_array().unwrap().len();
    assert_eq!(pushes, 8, "services and controllers assets");
    assert!(log.contains("organize|Lobby|ASSETS|pushed=8|present=0|failed=0"), "{log}");
    assert!(
        !lobby.root.join("shared").exists() && !lobby.root.join("places").exists(),
        "no script trees on disk"
    );

    let commits = lobby.calls("commit:commit");
    let transfers = lobby.calls("transfer");
    let again = organized(&lobby, "Lobby");
    assert!(again.contains("organize|Lobby|CURRENT"), "{again}");
    assert!(again.contains("pushed=0|present=8"), "{again}");
    assert_eq!(lobby.calls("commit:commit"), commits, "rerun commits nothing");
    assert_eq!(lobby.calls("transfer"), transfers, "rerun pushes nothing");
    assert_eq!(lobby.state()["commits"], 1);

    let arena = Game::new(1002, json!({}));
    let log = organized(&arena, "Match");
    assert!(log.contains("organize|Match|COMMITTED"), "{log}");
    for path in [
        "ServerScriptService/PlaceServices/Round",
        "StarterPlayer/StarterPlayerScripts/PlaceControllers/Movement",
        "ServerScriptService/Services/Combat",
    ] {
        assert!(arena.instance(path).is_some(), "{path}");
    }
    assert_eq!(
        arena.instance("ServerScriptService/Tests").unwrap()["attributes"]["HarnessPlace"],
        "Match"
    );
}

#[test]
fn studio_organize_refuses_a_wrong_place_id_and_local_files() {
    let wrong = Game::new(9999, json!({}));
    let out = wrong.run(&["studio", "organize", "--place", "Lobby", "--studio-id", "fake"]);
    assert_eq!(out.status.code(), Some(2), "{}", text(&out));
    assert!(text(&out).contains("organize|Lobby|REFUSED|wrong-place"), "{}", text(&out));
    let out = wrong.run(&["studio", "organize", "--place", "Lobby"]);
    assert!(text(&out).contains("REFUSED|no-studio"), "{}", text(&out));
    assert_eq!(wrong.calls("commit"), 0);

    // The list omits the PlaceId; the probe's PlaceId still refuses.
    let unlisted = Game::new(
        9999,
        json!({"studios": [{"id": "fake", "name": "Fake", "mode": "Edit", "persistedToCloud": true}]}),
    );
    let out = unlisted.run(&["studio", "organize", "--place", "Lobby", "--studio-id", "fake"]);
    assert!(text(&out).contains("REFUSED|wrong-place"), "{}", text(&out));
    assert_eq!(unlisted.calls("commit"), 0);

    let local = Game::new(
        1001,
        json!({"studios": [{"id": "fake", "name": "a.rbxl", "mode": "Edit", "file": "/tmp/a.rbxl"}]}),
    );
    let out = local.run(&["studio", "organize", "--place", "Lobby", "--studio-id", "fake"]);
    assert!(text(&out).contains("REFUSED|local-place"), "{}", text(&out));
    assert!(local.state()["calls"].is_null(), "nothing ran in a local place");

    let unmapped = Game::new(1001, json!({}));
    fs::write(unmapped.root.join("AGENTS.md"), "# Game\n\n## places\n\n- Lobby\n").unwrap();
    let out = unmapped.run(&["studio", "organize", "--place", "Lobby"]);
    assert!(text(&out).contains("REFUSED|place-unmapped"), "{}", text(&out));
}

#[test]
fn studio_scaffold_test_specs_are_created_in_studio() {
    let game = Game::new(1001, json!({}));
    let out = game.run(&[
        "scaffold", "module", "--test", "Fix.Shop", "--place", "Lobby", "--studio-id", "fake",
    ]);
    let log = text(&out);
    assert!(out.status.success(), "{log}");
    assert!(log.contains("ServerScriptService/Tests/Fix.Shop|Script|place=Lobby|TestSupport=pushed"), "{log}");
    let tests = game.instance("ServerScriptService/Tests").unwrap();
    assert_eq!(tests["class"], "Folder");
    assert_eq!(tests["attributes"]["HarnessPlace"], "Lobby");
    let spec = game.instance("ServerScriptService/Tests/Fix.Shop").unwrap();
    assert_eq!(spec["class"], "Script");
    assert!(spec["source"].as_str().unwrap().contains("id = \"Fix.Shop\""));
    assert!(game.instance("ServerScriptService/Tests/TestSupport").is_some());
    assert_eq!(game.state()["commits"], 1);
    assert!(!game.root.join("tests").exists(), "nothing on disk");

    let out = game.run(&[
        "scaffold", "module", "--test", "Fix.Shop", "--place", "Lobby", "--studio-id", "fake",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out).contains("test exists"), "{}", text(&out));

    let out = game.run(&[
        "scaffold", "module", "--test", "Diagnose.Pets", "--place", "Lobby", "--side", "client",
        "--studio-id", "fake",
    ]);
    assert!(out.status.success(), "{}", text(&out));
    let client = game
        .instance("StarterPlayer/StarterPlayerScripts/Tests/Diagnose.Pets")
        .unwrap();
    assert_eq!(client["class"], "LocalScript");
    let pushes = game.state()["pushes"].as_array().unwrap().len();
    let out = game.run(&[
        "scaffold", "module", "--test", "Measure.Pets", "--place", "Lobby", "--side", "client",
        "--studio-id", "fake",
    ]);
    assert!(text(&out).contains("TestSupport=present"), "{}", text(&out));
    assert_eq!(game.state()["pushes"].as_array().unwrap().len(), pushes);

    let out = game.run(&[
        "scaffold", "module", "--test", "Fix.Shop", "--place", "Match", "--studio-id", "fake",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out).contains("wrong-place"), "{}", text(&out));
}

#[test]
fn check_project_names_a_testsupport_older_than_the_harness() {
    let game = Game::new(1001, json!({}));
    organized(&game, "Lobby");
    let home = tempfile::tempdir().unwrap();
    let options = StudioOptions {
        studio_id: None,
        mcp_cmd: Some(game.mcp_cmd()),
        home: Some(home.path().to_path_buf()),
    };
    let stale = || -> Vec<String> {
        let (_, notes) = validate_report(&game.root, &options);
        notes.into_iter().filter(|n| n.starts_with("harness-package:Lobby|STALE")).collect()
    };
    assert_eq!(stale(), [""; 0], "a place without TestSupport is not stale");
    let mut scripts = game.state()["scripts"].as_array().unwrap().clone();
    let support = Path::new(env!("CARGO_MANIFEST_DIR")).join("shared/test_support");
    for file in fs::read_dir(support).unwrap().flatten() {
        let name = file.file_name().to_string_lossy().trim_end_matches(".luau").to_string();
        scripts.push(json!({"path": format!("ReplicatedStorage/TestSupport/{name}"), "class": "ModuleScript",
                            "source": fs::read_to_string(file.path()).unwrap()}));
    }
    game.set_state("scripts", json!(scripts));
    assert_eq!(stale(), [""; 0]);
    let runner = scripts.iter_mut().find(|s| s["path"] == "ReplicatedStorage/TestSupport/Runner").unwrap();
    runner["source"] = json!("return {}\n");
    game.set_state("scripts", json!(scripts));
    let notes = stale();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains(" 1 of ") && notes[0].contains("push TestSupport --studio-id fake --replace"), "{notes:?}");
}

#[test]
fn studio_check_project_reads_the_studio_tree_and_session_start() {
    let game = Game::new(1001, json!({}));
    let mut manifest: Value =
        serde_json::from_str(&fs::read_to_string(game.root.join("manifest.json")).unwrap())
            .unwrap();
    manifest["layout"] = json!("studio");
    fs::write(game.root.join("manifest.json"), manifest.to_string()).unwrap();
    let home = tempfile::tempdir().unwrap();
    let options = StudioOptions {
        studio_id: None,
        mcp_cmd: Some(game.mcp_cmd()),
        home: Some(home.path().to_path_buf()),
    };
    let studio_errors = |errors: &[String], prefix: &str| -> Vec<String> {
        errors
            .iter()
            .filter(|e| e.starts_with(prefix))
            .cloned()
            .collect()
    };
    let (errors, _) = validate_report(&game.root, &options);
    for absent in ["project Lobby", "place path is absent", "asset links"] {
        assert!(
            !errors.iter().any(|e| e.contains(absent)),
            "file-layout check ran: {absent} in {errors:?}"
        );
    }
    assert!(errors.iter().any(|e| e.starts_with("session start: no check is recorded")));
    let before = studio_errors(&errors, "studio Lobby:");
    assert!(
        before
            .iter()
            .any(|e| e.contains("ServerScriptService/Services is absent")),
        "{before:?}"
    );

    organized(&game, "Lobby");
    let status = rblx_harness::session_start::status_file(home.path(), &game.root);
    fs::create_dir_all(status.parent().unwrap()).unwrap();
    fs::write(&status, json!({"blockers": [], "lines": []}).to_string()).unwrap();
    fs::write(game.root.join("Stray.luau"), "return 1\n").unwrap();
    let (errors, notes) = validate_report(&game.root, &options);
    assert!(studio_errors(&errors, "studio").is_empty(), "{errors:?}");
    assert!(!errors.iter().any(|e| e.starts_with("session start")), "{errors:?}");
    assert!(notes.iter().any(|n| n.starts_with("studio:Lobby|READY")), "{notes:?}");
    assert!(notes.iter().any(|n| n.starts_with("studio:Match|SKIPPED")), "{notes:?}");
    assert!(errors.iter().any(|e| e == "file guard: the Studio layout keeps scripts in Studio only: Stray.luau"));
    // With nothing wrong the result is one line that keeps the Studio id. A failure prints every
    // note and closes with FAILED on stdout.
    let ready = report_lines(&[], &notes);
    assert_eq!(ready.len(), 1, "{ready:?}");
    assert!(ready[0].starts_with("project-gate|READY|studio:Lobby READY studio=fake|"), "{ready:?}");
    assert!(ready[0].contains("|studio:Match SKIPPED"), "{ready:?}");
    let stale = ["studio:Lobby|PLAY-MODE-STALE|x".to_string()];
    assert_eq!(report_lines(&[], &stale), ["project-gate|NOTE|studio:Lobby|PLAY-MODE-STALE|x", "project-gate|READY"]);
    let failed = report_lines(&errors, &notes);
    assert_eq!(failed.len(), notes.len() + 1);
    assert_eq!(failed.last(), Some(&format!("project-gate|FAILED|errors={}", errors.len())));

    fs::write(&status, json!({"blockers": ["luau-lsp|BLOCKED|x"]}).to_string()).unwrap();
    let mut state = game.state();
    for node in state["instances"].as_array_mut().unwrap() {
        if node["path"] == "ServerScriptService/PlaceServices" {
            node["attributes"]["HarnessPlace"] = json!("Match");
        }
    }
    game.set_state("instances", state["instances"].clone());
    let (errors, _) = validate_report(&game.root, &options);
    assert!(errors.iter().any(|e| e == "session start: blocked: luau-lsp|BLOCKED|x"));
    assert_eq!(
        studio_errors(&errors, "studio"),
        ["studio Lobby: ServerScriptService/PlaceServices lacks HarnessPlace=Lobby"]
    );
}
