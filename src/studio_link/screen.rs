//! `studio screen`: the Mac's lock state, pictures of a Studio view or built-in window, and
//! clicks and key presses. Everything but the lock reading goes through the Studio connector,
//! so it works without focusing Studio. Pictures and input wake the display first: Studio draws
//! nothing while it sleeps, and holds input until it wakes. Every reply carries the lock state,
//! and input holds the drive lease first.
use super::{unescape_segment, StudioRpc};
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::Engine;
use clap::{Args, Parser, Subcommand, ValueEnum};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    fs,
    io::Write,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

/// Seconds a Studio connector call may take.
const CALL_SECONDS: u64 = 30;
/// Longest wait for the lock to clear once the display wakes. A password lock stays.
const WAKE_WAIT: Duration = Duration::from_secs(4);
/// Time Studio needs to draw again after the display wakes.
const DRAW_WAIT: Duration = Duration::from_secs(1);
/// Normalized fragments of the names of built-in windows that show script text.
const SCRIPT_WINDOWS: &[&str] = &[
    "script", "find", "replace", "breakpoint", "callstack", "watch", "debug", "snippet",
    "assistant", "commandbar", "diff", "compare",
];
const LOCKED_INPUT: &str =
    "the connector accepted input while the screen is locked; each key press then takes about 5 s, so allow for it in timeouts and read its effect back before counting it";

#[derive(Parser)]
#[command(name = "studio screen", about = "See and click Studio through its connector")]
struct ScreenArgs {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Print `locked` or `unlocked`.
    State {
        #[arg(long, hide = true)]
        lock_cmd: Option<String>,
    },
    /// Save one picture of a view or a built-in window.
    Capture {
        #[command(flatten)]
        target: Target,
        /// Project-relative file in a dot folder, such as .harness/captures/view.jpg: `.jpg` for
        /// a view, `.png` for a window.
        #[arg(long)]
        out: String,
    },
    /// Left-click a running client's view, or a built-in window.
    Click {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        lease: Lease,
        /// GuiObject to click at its center, such as LocalPlayer.PlayerGui.Shop.Buy.
        #[arg(long, conflicts_with_all = ["x", "y", "window"])]
        path: Option<String>,
        /// Position in AbsolutePosition space: a view picture's pixels minus the top bar inset, or
        /// a window picture's pixels.
        #[arg(long, requires = "y", required_unless_present = "path")]
        x: Option<f64>,
        #[arg(long, requires = "x")]
        y: Option<f64>,
    },
    /// Press and release one key in a running client.
    Press {
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        lease: Lease,
        /// Enum.KeyCode name, such as K or Space. A gamepad key reaches the game as Keyboard input.
        #[arg(long)]
        key: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "PascalCase")]
enum Side {
    Client,
    Server,
    Edit,
}

impl Side {
    fn name(self) -> &'static str {
        match self {
            Side::Client => "Client",
            Side::Server => "Server",
            Side::Edit => "Edit",
        }
    }
}

#[derive(Args)]
struct Target {
    #[arg(long)]
    studio_id: String,
    /// View to use. A `--window` needs none.
    #[arg(long, required_unless_present = "window")]
    side: Option<Side>,
    /// Open built-in Studio window, such as Explorer.
    #[arg(long)]
    window: Option<String>,
    #[arg(long, hide = true)]
    lock_cmd: Option<String>,
    #[arg(long, hide = true)]
    wake_cmd: Option<String>,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

#[derive(Args, Default)]
pub(crate) struct Lease {
    /// Agent that drives Studio; defaults to the agent host's thread or session id.
    #[arg(long)]
    pub(crate) owner: Option<String>,
    /// Number of a drive lease `--owner` already holds from `harness coord begin --drive`.
    #[arg(long)]
    pub(crate) lease: Option<i64>,
}

/// What an action found: the reply to print, or a refusal's fields.
type Outcome = std::result::Result<Value, Value>;

/// A refusal for something only the real screen can show or take.
fn real_screen(name: &str, why: &str) -> Value {
    json!({"cause": "needs-real-screen", "needs_real_screen": name, "detail": why})
}

/// `locked`, `unlocked` or, when the console session cannot be read, `unknown`.
fn lock_state(cmd: Option<&str>) -> &'static str {
    let argv = match cmd.map(shell_words::split) {
        Some(Ok(argv)) if !argv.is_empty() => argv,
        Some(_) => return "unknown",
        None => ["ioreg", "-n", "Root", "-d1", "-a"].map(String::from).to_vec(),
    };
    let Ok(output) = Command::new(&argv[0]).args(&argv[1..]).output() else {
        return "unknown";
    };
    let text = String::from_utf8_lossy(&output.stdout);
    if !text.contains("<key>IOConsoleUsers</key>") {
        return "unknown";
    }
    let locked = Regex::new(r"<key>CGSSessionScreenIsLocked</key>\s*<true/>").unwrap();
    if locked.is_match(&text) { "locked" } else { "unlocked" }
}

/// Wakes the display, keeps it awake until this process exits and returns the lock state after.
/// It enters no password, so a screen locked with one stays locked.
fn wake_display(target: &Target) -> &'static str {
    let lock = target.lock_cmd.as_deref();
    let before = lock_state(lock);
    let pid = std::process::id().to_string();
    let argv = match target.wake_cmd.as_deref().map(shell_words::split) {
        Some(Ok(argv)) if !argv.is_empty() => argv,
        Some(_) => return before,
        None => ["caffeinate", "-d", "-u", "-w", &pid].map(String::from).to_vec(),
    };
    let child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return before };
    if before != "locked" {
        return before;
    }
    let end = Instant::now() + WAKE_WAIT;
    let mut state = before;
    while state == "locked" && Instant::now() < end {
        if matches!(child.try_wait(), Ok(Some(status)) if !status.success()) {
            return state;
        }
        sleep(Duration::from_millis(250));
        state = lock_state(lock);
    }
    sleep(DRAW_WAIT);
    state
}

/// A project-relative picture path inside a dot folder, with one of `extensions`.
fn picture_file(name: &str, extensions: &[&str]) -> Result<PathBuf> {
    let path = Path::new(name);
    let parts: Vec<Component> = path.components().collect();
    ensure!(
        parts.iter().all(|c| matches!(c, Component::Normal(_))),
        "use a project-relative file path without '..'"
    );
    ensure!(
        parts.len() > 1
            && parts[..parts.len() - 1]
                .iter()
                .any(|c| c.as_os_str().to_string_lossy().starts_with('.')),
        "keep pictures in a dot folder such as .harness/captures/"
    );
    ensure!(
        path.extension().is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x))),
        "Studio sends this picture as .{}; name the file that way",
        extensions[0]
    );
    Ok(path.to_path_buf())
}

/// The connector's instance path: dot-joined from `game`, `LocalPlayer` or `Workspace`. Takes a
/// JSON array of names, a `/` path with `%XX` escapes, or a dot path.
fn instance_target(text: &str) -> Result<String> {
    let text = text.trim();
    let path = if text.starts_with('[') || text.contains('/') {
        let names: Vec<String> = if text.starts_with('[') {
            serde_json::from_str(text).context("--path JSON must be an array of instance names")?
        } else {
            text.split('/').map(unescape_segment).collect::<Result<_>>()?
        };
        ensure!(
            names.iter().all(|n| !n.is_empty() && !n.contains('.')),
            "the connector cannot address an instance name that is empty or holds a dot; use --x and --y"
        );
        names.join(".")
    } else {
        text.to_string()
    };
    ensure!(
        ["game.", "LocalPlayer.", "Workspace."].iter().any(|root| path.starts_with(root)),
        "--path starts at game, LocalPlayer or Workspace"
    );
    Ok(path)
}

/// Runs this harness on the project with `input` on stdin and returns its JSON reply.
pub(crate) fn harness(args: &[&str], input: &str) -> Result<Value> {
    let mut child = Command::new(std::env::current_exe()?)
        .args(["--root", "."])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    child.stdin.take().unwrap().write_all(input.as_bytes())?;
    let output = child.wait_with_output()?;
    serde_json::from_slice(&output.stdout).context("the lease command gave no JSON reply")
}

/// The agent a lease is for: the one named, or this agent session.
pub(crate) fn lease_owner(lease: &Lease) -> Option<String> {
    lease
        .owner
        .clone()
        .or_else(|| Some(crate::lsp::session_key()).filter(|key| key != "session"))
}

/// Holds the drive lease before `tool` is sent: renews the numbered lease, or takes one the way
/// the driving hook does for that tool. Returns the lease's owner.
pub(crate) fn hold_lease(lease: &Lease, tool: &str) -> Result<std::result::Result<String, Value>> {
    let Some(owner) = lease_owner(lease) else {
        return Ok(Err(json!({"cause": "drive-lease",
            "detail": "pass --owner <id>: input needs the drive lease, and no agent session names its owner"})));
    };
    let (held, reason) = match lease.lease {
        Some(number) => {
            let reply = harness(
                &["coord", "check", "--drive", "--owner", &owner, "--lease", &number.to_string()],
                "",
            )?;
            let state = reply["state"].as_str().unwrap_or("unknown").to_string();
            (state == "owned", format!("lease {number} of {owner} is {state}"))
        }
        None => {
            let event = json!({"hook_event_name": "PreToolUse", "session_id": owner,
                "tool_name": format!("mcp__Roblox_Studio__{tool}"), "tool_input": {}});
            let reply = harness(&["hook", "drive"], &event.to_string())?;
            let reason = reply["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .or(reply["systemMessage"].as_str())
                .unwrap_or("the drive lease gave no answer");
            (reply == json!({}), reason.to_string())
        }
    };
    if held {
        return Ok(Ok(owner));
    }
    let holder = harness(&["coord", "check", "--drive"], "")?["owners"][0]
        .as_str()
        .map(|name| name.trim_end_matches(":drive").to_string());
    let detail = if holder.as_ref() == Some(&owner) {
        format!("{owner} holds the drive lease from `harness coord begin`; pass its number as --lease")
    } else {
        reason
    };
    Ok(Err(json!({"cause": "drive-lease", "owner": holder, "detail": detail})))
}

fn normalized(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// Whether the connector lists `studio_id` in Play.
fn in_play(rpc: &mut StudioRpc, studio_id: &str) -> Result<bool> {
    let studios = rpc.list_studios()?;
    let studio = studios
        .iter()
        .find(|s| s["id"] == studio_id)
        .ok_or_else(|| anyhow!("unknown-studio: {studio_id} is not listed; list the open Studios and retry"))?;
    Ok(studio["mode"] == "Play")
}

/// The connector id of the open built-in window `name`, matched by window or plugin name.
/// Refuses windows that show script text, plugin windows and windows the connector cannot use.
fn window_id(rpc: &mut StudioRpc, name: &str, play: bool) -> Result<std::result::Result<String, Value>> {
    let wanted = normalized(name);
    let holds_scripts = |name: &str| SCRIPT_WINDOWS.iter().any(|part| normalized(name).contains(part));
    let script_text = || {
        json!({"cause": "shows-script-text",
            "detail": format!("{name} can show script text, which stays in Studio")})
    };
    if holds_scripts(&wanted) {
        return Ok(Err(script_text()));
    }
    let row = Regex::new(r"plugin_gui_id: (\S+) \| plugin: ([^|]+?) \|").unwrap();
    let listed = rpc.call("list_plugin_guis", json!({}), None)?;
    let windows: Vec<(&str, &str, &str)> = row
        .captures_iter(&listed)
        .map(|c| {
            let (_, [id, plugin]) = c.extract();
            (id, id.rsplit_once(".rbxm_").map_or(id, |(_, window)| window), plugin)
        })
        .collect();
    let found = windows
        .iter()
        .find(|(id, window, _)| {
            let window = normalized(window);
            *id == name || window == wanted || window.strip_suffix("plugin") == Some(&wanted)
        })
        .or_else(|| windows.iter().find(|(_, _, plugin)| normalized(plugin) == wanted));
    let built_in = Regex::new(r"^[a-z]+_(?:sa)?builtin_").unwrap();
    if let Some((id, window, plugin)) = found {
        return Ok(if !built_in.is_match(id) {
            Err(json!({"cause": "not-built-in", "detail": format!("{name} belongs to an installed plugin")}))
        } else if holds_scripts(window) || holds_scripts(plugin) {
            Err(script_text())
        } else if play && id.starts_with("edit_") {
            Err(json!({"cause": "edit-window-in-play",
                "detail": format!("{name} draws blank and takes no input until Play stops")}))
        } else {
            Ok(id.to_string())
        });
    }
    let toggle = Regex::new(r"pluginId: ([^|]+?) \| itemId: [^|]+ \| text: ([^|]+?) \| open: (true|false)").unwrap();
    let actions = rpc.call("list_plugin_actions", json!({}), None)?;
    let closed = toggle.captures_iter(&actions).any(|c| {
        let (_, [plugin, label, open]) = c.extract();
        open == "false" && (normalized(plugin) == wanted || normalized(label) == wanted)
    });
    let mut refusal = if closed {
        json!({"cause": "window-closed", "detail": format!(
            "turn {name} on with its Studio toggle, then retry; a window that stays off this list needs the real screen")})
    } else {
        real_screen(name, "the connector lists no such window: native windows such as Properties and Output, and dialogs, show only on the real screen")
    };
    refusal["windows"] = windows
        .iter()
        .filter(|(id, window, plugin)| {
            built_in.is_match(id) && !holds_scripts(window) && !holds_scripts(plugin)
        })
        .map(|(_, window, _)| *window)
        .collect();
    Ok(Err(refusal))
}

/// Calls `tool` and returns the reply's picture as its MIME type and bytes.
fn picture(rpc: &mut StudioRpc, tool: &str, arguments: Value) -> Result<Option<(String, Vec<u8>)>> {
    let result = rpc.request("tools/call", json!({"name": tool, "arguments": arguments}))?;
    let items = result["content"].as_array().map_or(&[][..], Vec::as_slice);
    if result["isError"] == true {
        let text = items.iter().find_map(|item| item["text"].as_str()).unwrap_or(tool);
        bail!("studiomcp-tool-error: {text}")
    }
    let Some(image) = items.iter().find(|item| item["type"] == "image") else {
        return Ok(None);
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(image["data"].as_str().unwrap_or(""))
        .context("the picture is not valid base64")?;
    let mime = image["mimeType"].as_str().unwrap_or("").to_string();
    Ok(Some((mime, bytes)).filter(|(_, bytes)| !bytes.is_empty()))
}

fn capture(target: &Target, out: &str) -> Result<Outcome> {
    let (mime, extensions) = match target.window {
        Some(_) => ("image/png", &["png"][..]),
        None => ("image/jpeg", &["jpg", "jpeg"][..]),
    };
    let file = match picture_file(out, extensions) {
        Ok(file) => file,
        Err(e) => return Ok(Err(json!({"cause": "bad-path", "detail": e.to_string()}))),
    };
    if target.window.is_none() && target.side == Some(Side::Server) {
        return Ok(Err(real_screen("the Server view", "the connector pictures only the Client and Edit views")));
    }
    let id = &target.studio_id;
    let mut rpc = StudioRpc::new(target.mcp_cmd.as_deref(), CALL_SECONDS)?;
    rpc.set_target(id);
    let (shown, tool, arguments, mut reply) = match (&target.window, target.side) {
        (Some(name), _) => {
            let play = in_play(&mut rpc, id)?;
            let window = match window_id(&mut rpc, name, play)? {
                Ok(window) => window,
                Err(refusal) => return Ok(Err(refusal)),
            };
            (format!("the {name} window"), "capture_plugin_gui",
                json!({"studio_id": id, "plugin_gui_id": window}), json!({"window": window}))
        }
        (None, side) => {
            let side = side.context("capture needs --side or --window")?.name();
            (format!("the {side} view"), "screen_capture",
                json!({"studio_id": id, "datamodel_type": side, "capture_id": "ScreenCapture_1"}),
                json!({"side": side}))
        }
    };
    let Some((sent, bytes)) = picture(&mut rpc, tool, arguments)? else {
        return Ok(Err(real_screen(&shown, "the connector answered without a picture")));
    };
    ensure!(sent == mime, "picture-format: expected {mime}, got {sent}");
    fs::create_dir_all(file.parent().unwrap())?;
    let temp = file.with_extension("tmp");
    fs::write(&temp, &bytes)?;
    fs::rename(&temp, &file)?;
    reply["status"] = json!("captured");
    reply["out"] = json!(out);
    reply["bytes"] = json!(bytes.len());
    Ok(Ok(reply))
}

/// Sends one input action to the running client's view or a built-in window, under the lease.
fn send(target: &Target, lease: &Lease, tool: &str, action: Value) -> Result<Outcome> {
    if let (None, Some(side @ (Side::Edit | Side::Server))) = (&target.window, target.side) {
        return Ok(Err(real_screen(
            &format!("input to the {} view", side.name()),
            "the connector's input is proven only for a running client's view and built-in windows",
        )));
    }
    if let Err(refusal) = hold_lease(lease, tool)? {
        return Ok(Err(refusal));
    }
    let id = &target.studio_id;
    let mut rpc = StudioRpc::new(target.mcp_cmd.as_deref(), CALL_SECONDS)?;
    rpc.set_target(id);
    let mut arguments = json!({"datamodel_type": "Client", "actions": [action]});
    let mut reply = json!({"side": "Client"});
    if let Some(name) = &target.window {
        let play = in_play(&mut rpc, id)?;
        let window = match window_id(&mut rpc, name, play)? {
            Ok(window) => window,
            Err(refusal) => return Ok(Err(refusal)),
        };
        arguments["datamodel_type"] = json!(if play { "Client" } else { "Edit" });
        arguments["plugin_gui_id"] = json!(window);
        reply = json!({"window": window});
    }
    rpc.call(tool, arguments, None)?;
    reply["status"] = json!("sent");
    reply["action"] = action;
    Ok(Ok(reply))
}

fn click(target: &Target, lease: &Lease, path: Option<&str>, x: Option<f64>, y: Option<f64>) -> Result<Outcome> {
    let mut action = json!({"action": "mouseButtonClick", "mouse_button": "left"});
    if let Some(path) = path {
        match instance_target(path) {
            Ok(path) => action["instance_path"] = json!(path),
            Err(e) => return Ok(Err(json!({"cause": "bad-path", "detail": e.to_string()}))),
        }
    } else {
        action["x"] = json!(x);
        action["y"] = json!(y);
    }
    send(target, lease, "user_mouse_input", action)
}

fn press(target: &Target, lease: &Lease, key: &str) -> Result<Outcome> {
    if target.window.is_some() {
        return Ok(Err(real_screen("typing in a Studio window", "the connector's key presses are proven only for a running client")));
    }
    send(target, lease, "user_keyboard_input", json!({"action": "keyPress", "key_code": key}))
}

/// Prints one JSON reply with the lock state and returns the exit code: 0 done, 2 refused, 3 when
/// the connector or the Studio is not reachable.
fn finish(screen: &str, input: bool, outcome: Result<Outcome>) -> i32 {
    let (mut reply, code) = match outcome {
        Ok(Ok(mut reply)) => {
            if input && screen == "locked" {
                reply["note"] = json!(LOCKED_INPUT);
            }
            (reply, 0)
        }
        Ok(Err(mut refusal)) => {
            refusal["status"] = json!("refused");
            (refusal, 2)
        }
        Err(e) => {
            let text = format!("{e:#}");
            let cause = text.split(": ").next().unwrap_or("").to_string();
            let reachable = cause == "studiomcp-tool-error"
                || !(cause.starts_with("studiomcp") || cause == "unknown-studio");
            let status = if reachable { "refused" } else { "unavailable" };
            (json!({"status": status, "cause": cause, "detail": text}), if reachable { 2 } else { 3 })
        }
    };
    reply["screen"] = json!(screen);
    println!("{reply}");
    code
}

/// Runs `harness studio screen <state|capture|click|press>`.
pub fn run(args: &[OsString]) -> Result<i32> {
    let argv = std::iter::once(OsString::from("studio screen")).chain(args.iter().cloned());
    let parsed = match ScreenArgs::try_parse_from(argv) {
        Ok(parsed) => parsed,
        Err(e) => {
            e.print()?;
            return Ok(e.exit_code());
        }
    };
    Ok(match &parsed.action {
        Action::State { lock_cmd } => {
            let screen = lock_state(lock_cmd.as_deref());
            println!("{screen}");
            if screen == "unknown" { 3 } else { 0 }
        }
        Action::Capture { target, out } => {
            finish(wake_display(target), false, capture(target, out))
        }
        Action::Click { target, lease, path, x, y } => {
            finish(wake_display(target), true, click(target, lease, path.as_deref(), *x, *y))
        }
        Action::Press { target, lease, key } => {
            finish(wake_display(target), true, press(target, lease, key))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_targets_join_with_dots() {
        for text in [
            "LocalPlayer.PlayerGui.Shop",
            "LocalPlayer/PlayerGui/Shop",
            r#"["LocalPlayer","PlayerGui","Shop"]"#,
        ] {
            assert_eq!(instance_target(text).unwrap(), "LocalPlayer.PlayerGui.Shop");
        }
        assert!(instance_target("LocalPlayer/PlayerGui/A.B").is_err());
        assert!(instance_target("PlayerGui.Shop").is_err());
    }
}
