//! `studio screen`: lock state, pictures and input through the connector, against the fake
//! StudioMCP in tests/fixtures/screen.
#[path = "support/git.rs"]
mod git;

use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const GUIS: [&str; 5] = [
    "- plugin_gui_id: edit_user_Shop.rbxm_ShopAuthoring | plugin: Shop.rbxm | dataModel: Edit | type: Local",
    "- plugin_gui_id: edit_builtin_MaterialManager.rbxm_MaterialManager | plugin: MaterialManager | dataModel: Edit | type: Asset",
    "- plugin_gui_id: rplg_sabuiltin_AssetManager.rbxm_AssetManager | plugin: AssetManager | dataModel: Standalone | type: Standalone",
    "- plugin_gui_id: rplg_sabuiltin_ExplorerPlugin.rbxm_ExplorerPlugin | plugin: ExplorerPlugin | dataModel: Standalone | type: Standalone",
    "- plugin_gui_id: rplg_sabuiltin_FindReplaceAll.rbxm_FindReplaceAll | plugin: FindReplaceAll | dataModel: Standalone | type: Standalone",
];
const ACTIONS: [&str; 2] = [
    "- dataModel: Standalone | pluginType: Feature | pluginId: Properties | itemId: Toggle | text: Properties | open: true",
    "- dataModel: Standalone | pluginType: Feature | pluginId: Toolbox | itemId: Toggle | text: Toolbox | open: false",
];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screen").join(name)
}

struct Fake {
    dir: tempfile::TempDir,
    lock: &'static str,
}

impl Fake {
    /// A Git project beside a Studio in `mode`, with the screen faked as `lock`.
    fn new(mode: &str, lock: &'static str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let state = json!({
            "place_id": 7, "mode": mode, "scripts": [], "guis": GUIS, "actions": ACTIONS,
            "studios": [{"id": "fake", "name": "Game", "mode": mode, "placeId": 7, "persistedToCloud": true}],
        });
        fs::write(dir.path().join("studio.json"), state.to_string()).unwrap();
        let project = dir.path().join("project");
        git::init(&project);
        git::commit_all(&project, "init");
        Self { dir, lock }
    }

    fn project(&self) -> PathBuf {
        self.dir.path().join("project")
    }

    fn state(&self) -> Value {
        serde_json::from_slice(&fs::read(self.dir.path().join("studio.json")).unwrap()).unwrap()
    }

    fn edit(&self, key: &str, value: Value) {
        let mut state = self.state();
        state[key] = value;
        fs::write(self.dir.path().join("studio.json"), state.to_string()).unwrap();
    }

    /// Calls of `tool` that reached the fake Studio.
    fn sent(&self, tool: &str) -> Vec<Value> {
        self.state()["sent"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|call| call["tool"] == tool)
            .map(|call| call["arguments"].clone())
            .collect()
    }

    fn harness(&self, args: &[&str]) -> (i32, Value, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(["--root", self.project().to_str().unwrap()])
            .args(args)
            .env("HOME", self.dir.path())
            .env_remove("CODEX_THREAD_ID")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let text = format!("{stdout}{}", String::from_utf8_lossy(&output.stderr));
        let value = stdout
            .lines()
            .rev()
            .find_map(|line| serde_json::from_str(line).ok())
            .unwrap_or(Value::Null);
        (output.status.code().unwrap_or(-1), value, text)
    }

    /// Runs one `studio screen` action on the fake Studio with the faked lock reading, which no
    /// wake clears.
    fn screen(&self, args: &[&str]) -> (i32, Value, String) {
        self.screen_waking(args, &lock_cmd(self.lock), "/usr/bin/false")
    }

    fn screen_waking(&self, args: &[&str], lock: &str, wake: &str) -> (i32, Value, String) {
        let studio = format!(
            "/usr/bin/python3 '{}' '{}'",
            fixture("fake_studio.py").display(),
            self.dir.path().join("studio.json").display()
        );
        let mut all = vec!["studio", "screen"];
        all.extend_from_slice(args);
        all.extend_from_slice(&["--studio-id", "fake", "--mcp-cmd", &studio, "--lock-cmd", lock, "--wake-cmd", wake]);
        self.harness(&all)
    }
}

fn lock_cmd(reading: &str) -> String {
    format!("/bin/cat '{}'", fixture(&format!("{reading}.plist")).display())
}

/// Files in the project outside `.git`.
fn files(root: &Path) -> Vec<String> {
    let mut found: Vec<String> = walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| e.file_name() != ".git")
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.path().strip_prefix(root).unwrap().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn studio_screen_state_reads_locked_and_unlocked() {
    let fake = Fake::new("Edit", "locked");
    for reading in ["locked", "unlocked"] {
        let (code, _, text) = fake.harness(&["studio", "screen", "state", "--lock-cmd", &lock_cmd(reading)]);
        assert_eq!((code, text.trim()), (0, reading));
    }
    // A reading without console sessions settles nothing.
    let (code, _, text) = fake.harness(&["studio", "screen", "state", "--lock-cmd", "/bin/echo none"]);
    assert_eq!((code, text.trim()), (3, "unknown"));
}

#[test]
fn studio_screen_capture_saves_one_picture_in_a_dot_folder() {
    let fake = Fake::new("Play", "locked");
    let out = ".harness/captures/view.jpg";
    let (code, reply, text) = fake.screen(&["capture", "--side", "Client", "--out", out]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(
        (&reply["status"], &reply["screen"], &reply["out"]),
        (&json!("captured"), &json!("locked"), &json!(out)),
        "{text}"
    );
    assert_eq!(files(&fake.project()), [out]);
    assert_eq!(
        fs::read(fake.project().join(out)).unwrap(),
        fs::read(fixture("view.jpg")).unwrap()
    );
    assert_eq!(fake.sent("screen_capture")[0]["datamodel_type"], "Client");

    let outside = fake.dir.path().join(".harness/view.jpg");
    for refused in [
        "captures/view.jpg",
        "view.jpg",
        ".view.jpg",
        ".harness/../view.jpg",
        outside.to_str().unwrap(),
        ".harness/captures/view.png",
        ".harness/captures/view.luau",
    ] {
        let (code, reply, text) = fake.screen(&["capture", "--side", "Client", "--out", refused]);
        assert_eq!((code, &reply["cause"]), (2, &json!("bad-path")), "{refused}: {text}");
        assert_eq!(reply["screen"], "locked", "{text}");
    }
    assert_eq!(files(&fake.project()), [out]);
    assert_eq!(fake.sent("screen_capture").len(), 1, "a refused path reached Studio");
}

#[test]
fn studio_screen_wakes_the_display_before_pictures_and_input() {
    let fake = Fake::new("Play", "locked");
    let reading = fake.dir.path().join("lock.plist");
    let lock = format!("/bin/cat '{}'", reading.display());
    let wake = format!("/bin/cp '{}' '{}'", fixture("unlocked.plist").display(), reading.display());
    for args in [
        &["capture", "--side", "Client", "--out", ".harness/captures/view.jpg"][..],
        &["click", "--side", "Client", "--x", "5", "--y", "5", "--owner", "mine"],
        &["press", "--side", "Client", "--key", "K", "--owner", "mine"],
    ] {
        // The display sleeps, and waking it clears the lock.
        fs::copy(fixture("locked.plist"), &reading).unwrap();
        let (code, reply, text) = fake.screen_waking(args, &lock, &wake);
        assert_eq!((code, &reply["screen"], &reply["note"]), (0, &json!("unlocked"), &Value::Null), "{text}");
    }
    // A lock that stays is reported with the input it took.
    let (code, reply, text) = fake.screen(&["press", "--side", "Client", "--key", "K", "--owner", "mine"]);
    assert_eq!((code, &reply["screen"]), (0, &json!("locked")), "{text}");
    assert!(reply["note"].is_string(), "{text}");
}

#[test]
fn studio_screen_names_what_needs_the_real_screen() {
    let fake = Fake::new("Play", "locked");
    let out = ["--out", ".harness/captures/view.jpg"];
    let png = ["--out", ".harness/captures/window.png"];
    let needs = |args: &[&str], name: &str| {
        let (code, reply, text) = fake.screen(args);
        assert_eq!(code, 2, "{text}");
        assert!(reply["needs_real_screen"].as_str().unwrap_or("").contains(name), "{text}");
        assert_eq!(reply["screen"], "locked", "{text}");
    };
    needs(&["capture", "--side", "Server", out[0], out[1]], "Server view");
    // Properties is open, yet the connector does not list it; a dialog is on neither list.
    needs(&["capture", "--window", "Properties", png[0], png[1]], "Properties");
    needs(&["capture", "--window", "Publish", png[0], png[1]], "Publish");
    needs(&["click", "--side", "Edit", "--x", "5", "--y", "5", "--owner", "a"], "Edit view");
    needs(&["press", "--side", "Edit", "--key", "K", "--owner", "a"], "Edit view");
    fake.edit("pictures", json!(false));
    needs(&["capture", "--side", "Client", out[0], out[1]], "Client view");
    assert!(files(&fake.project()).is_empty());

    // What Studio refuses keeps its reason beside the lock state.
    let edit = Fake::new("Edit", "unlocked");
    let (code, reply, text) = edit.screen(&["capture", "--side", "Client", out[0], out[1]]);
    assert_eq!((code, &reply["screen"]), (2, &json!("unlocked")), "{text}");
    assert!(reply["detail"].as_str().unwrap().contains("not available in Edit mode"), "{text}");
}

#[test]
fn studio_screen_windows_are_built_in_open_and_free_of_script_text() {
    let fake = Fake::new("Edit", "unlocked");
    let capture = |fake: &Fake, name: &str| {
        fake.screen(&["capture", "--window", name, "--out", ".harness/captures/window.png"])
    };
    for (name, id) in [
        ("MaterialManager", "edit_builtin_MaterialManager.rbxm_MaterialManager"),
        ("explorer", "rplg_sabuiltin_ExplorerPlugin.rbxm_ExplorerPlugin"),
    ] {
        let (code, reply, text) = capture(&fake, name);
        assert_eq!((code, &reply["window"]), (0, &json!(id)), "{text}");
        assert_eq!(fake.sent("capture_plugin_gui").last().unwrap()["plugin_gui_id"], id);
    }
    let pictures = fake.sent("capture_plugin_gui").len();
    for (name, cause) in [
        ("FindReplaceAll", "shows-script-text"),
        ("Command Bar", "shows-script-text"),
        ("ShopAuthoring", "not-built-in"),
        ("Toolbox", "window-closed"),
    ] {
        let (code, reply, text) = capture(&fake, name);
        assert_eq!((code, &reply["cause"]), (2, &json!(cause)), "{name}: {text}");
    }
    // The refusal lists the windows a retry can use, and only those.
    assert_eq!(
        capture(&fake, "Toolbox").1["windows"],
        json!(["MaterialManager", "AssetManager", "ExplorerPlugin"])
    );
    // During Play an Edit window draws blank and takes no input.
    let play = Fake::new("Play", "unlocked");
    let (code, reply, text) = capture(&play, "MaterialManager");
    assert_eq!((code, &reply["cause"]), (2, &json!("edit-window-in-play")), "{text}");
    assert_eq!(fake.sent("capture_plugin_gui").len(), pictures);
    assert!(play.sent("capture_plugin_gui").is_empty());
}

#[test]
fn studio_screen_input_holds_the_drive_lease() {
    let fake = Fake::new("Play", "locked");
    let click = ["click", "--side", "Client", "--path", "LocalPlayer.PlayerGui.Shop.Buy"];
    let run = |extra: &[&str]| fake.screen(&[&click[..], extra].concat());
    let (code, held, text) = fake.harness(&["coord", "begin", "--owner", "other", "--drive"]);
    assert_eq!(code, 0, "{text}");
    for extra in [&["--owner", "mine"][..], &["--owner", "mine", "--lease", "999"]] {
        let (code, reply, text) = run(extra);
        assert_eq!((code, &reply["cause"]), (2, &json!("drive-lease")), "{text}");
        assert_eq!((&reply["owner"], &reply["screen"]), (&json!("other"), &json!("locked")), "{text}");
    }
    let (code, reply, text) = fake.screen(&["press", "--side", "Client", "--key", "K", "--owner", "mine"]);
    assert_eq!((code, &reply["owner"]), (2, &json!("other")), "{text}");
    assert_eq!(fake.state()["sent"], Value::Null, "input was sent without the lease");

    // The holder sends with its own lease number.
    let lease = held["lease"].to_string();
    let (code, reply, text) = run(&["--owner", "other", "--lease", &lease]);
    assert_eq!((code, &reply["status"]), (0, &json!("sent")), "{text}");
    fake.harness(&["coord", "end", "--owner", "other", "--lease", &lease]);

    // With the lease free, input takes it as the driving hook does, and others wait.
    let (code, reply, text) = run(&["--owner", "mine"]);
    assert_eq!((code, &reply["status"]), (0, &json!("sent")), "{text}");
    let (_, reply, text) = fake.harness(&["coord", "check", "--drive"]);
    assert_eq!(reply["owners"], json!(["mine:drive"]), "{text}");
    assert_eq!(run(&["--owner", "late"]).1["owner"], "mine", "a second owner sent input");
    // Without an owner nothing says whose lease to take.
    assert_eq!(run(&[]).1["cause"], "drive-lease");
    assert_eq!(
        fake.sent("user_mouse_input"),
        vec![json!({"studio_id": "fake", "datamodel_type": "Client", "actions": [
            {"action": "mouseButtonClick", "mouse_button": "left", "instance_path": "LocalPlayer.PlayerGui.Shop.Buy"}]}); 2]
    );

    let (code, reply, text) = fake.screen(&["press", "--side", "Client", "--key", "K", "--owner", "mine"]);
    assert_eq!(code, 0, "{text}");
    assert!(reply["note"].as_str().unwrap_or_default().contains("each key press then takes about 5 s"), "{text}");
    assert_eq!(
        fake.sent("user_keyboard_input"),
        [json!({"studio_id": "fake", "datamodel_type": "Client", "actions": [
            {"action": "keyPress", "key_code": "K"}]})]
    );
    let (code, reply, text) = fake.screen(&[
        "click", "--window", "AssetManager", "--x", "85", "--y", "177", "--owner", "mine",
    ]);
    assert_eq!(code, 0, "{text}");
    assert_eq!(reply["window"], "rplg_sabuiltin_AssetManager.rbxm_AssetManager", "{text}");
    let last = fake.sent("user_mouse_input").pop().unwrap();
    assert_eq!(last["plugin_gui_id"], "rplg_sabuiltin_AssetManager.rbxm_AssetManager");
    assert_eq!((&last["actions"][0]["x"], &last["actions"][0]["y"]), (&json!(85.0), &json!(177.0)));
}
