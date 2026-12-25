//! `studio reload`: Luau that starts and drives the hot reload bridge in a running playtest,
//! printed for the agent or run in the chosen Studio windows.
use super::{
    asset, check, deliver, expected_digest, literal, luau_value, member_code, pairs_code,
    parse_pairs, running_side, side_guard, target_code, Inputs, Member, Windows,
};
use anyhow::{anyhow, bail, ensure, Result};
use clap::{Parser, Subcommand};
use regex::Regex;
use serde_json::Value;
use std::{
    fs,
    path::{Component, Path},
};

const PATCH_CORE: &str = include_str!("../../tools/hot_reload/PatchCore.luau");
const RUNNER: &str = include_str!("../../tools/hot_reload/Bridge.server.luau");
/// The modules the bridge script requires from its own folder.
const MODULES: [(&str, &str); 4] = [
    ("PatchCore", PATCH_CORE),
    ("Calls", include_str!("../../tools/hot_reload/Calls.luau")),
    ("GuiTargets", include_str!("../../tools/hot_reload/GuiTargets.luau")),
    ("Watch", include_str!("../../tools/hot_reload/Watch.luau")),
];

#[derive(Parser)]
#[command(name = "harness studio reload")]
pub(super) struct Reload {
    #[command(subcommand)]
    action: Action,
}

/// The bridge an action talks to.
#[derive(clap::Args)]
struct Bridge {
    /// Running datamodel that holds the bridge.
    #[arg(long, value_parser = running_side)]
    side: String,
    /// Session ID: 1-48 ASCII letters, digits, underscores or hyphens.
    #[arg(long, value_parser = session_id)]
    session: String,
    #[command(flatten)]
    windows: Windows,
}

#[derive(clap::Args)]
struct Patch {
    #[command(flatten)]
    bridge: Bridge,
    /// Module instance names as a JSON array, or `-` to read it from stdin.
    #[arg(long)]
    path: String,
    /// `flat` replaces a flat export table, `singleton` rebinds functions.
    #[arg(long, value_parser = ["flat", "singleton"], default_value = "flat")]
    mode: String,
    /// Flat candidate source, or `-` to read it from stdin.
    #[arg(long)]
    source: Option<String>,
    /// Singleton pairs: a JSON array of `{"find", "replace"}` objects, or `-` for stdin.
    #[arg(long)]
    pairs: Option<String>,
    /// Digest (`fnv1a32:<hex>:<len>`) the target's stored source must have.
    #[arg(long)]
    expected_digest: String,
    /// The target's current revision.
    #[arg(long)]
    revision: u64,
    /// Confirms that the module and its callers were reviewed.
    #[arg(long)]
    audited: bool,
    /// Seconds to wait for the patch to finish, 0-30.
    #[arg(long, value_parser = wait_seconds, default_value = "10")]
    wait: f64,
}

#[derive(Subcommand)]
enum Action {
    /// Create the bridge and wait until it is ready.
    Bootstrap {
        #[command(flatten)]
        bridge: Bridge,
        /// Seconds to wait until it is ready, 0-30.
        #[arg(long, value_parser = wait_seconds, default_value = "5")]
        wait: f64,
    },
    /// Report the bridge, or one patch target with --path.
    Status {
        #[command(flatten)]
        bridge: Bridge,
        /// Module instance names as a JSON array, or `-` to read it from stdin.
        #[arg(long)]
        path: Option<String>,
    },
    /// Patch a live module.
    Patch(Patch),
    /// Undo the last patch of a module.
    Undo {
        #[command(flatten)]
        bridge: Bridge,
        /// Module instance names as a JSON array, or `-` to read it from stdin.
        #[arg(long)]
        path: String,
        /// The target's current revision.
        #[arg(long)]
        revision: u64,
        /// Seconds to wait for the undo to finish, 0-30.
        #[arg(long, value_parser = wait_seconds, default_value = "10")]
        wait: f64,
    },
    /// Call a function on a live module, or collect a call that was still running.
    Invoke {
        #[command(flatten)]
        bridge: Bridge,
        /// Module instance names as a JSON array, or `-` to read it from stdin.
        #[arg(long, required_unless_present = "request")]
        path: Option<String>,
        #[command(flatten)]
        member: Member,
        /// RequestId of the running call to collect.
        #[arg(long, value_parser = request_id, conflicts_with_all = ["path", "method", "function", "args"])]
        request: Option<String>,
        /// Seconds to wait for the call, 0-30.
        #[arg(long, value_parser = wait_seconds, default_value = "5")]
        wait: f64,
    },
    /// Run the agent's own Luau files in the bridge's VM.
    Run {
        #[command(flatten)]
        bridge: Bridge,
        /// Project-relative `.luau` file in a dot folder; repeat it to join files in order.
        #[arg(long, required = true)]
        file: Vec<String>,
        /// JSON the files read as `Config`, or `-` to read it from stdin.
        #[arg(long)]
        config: Option<String>,
        /// Seconds to wait for the files to return, 0-30.
        #[arg(long, value_parser = wait_seconds, default_value = "5")]
        wait: f64,
    },
    /// List the GUI objects the client's player can click.
    Gui {
        #[command(flatten)]
        bridge: Bridge,
        /// Text the object's caption or `/`-joined path must hold, in any case.
        #[arg(long)]
        filter: Option<String>,
        /// Objects to skip; pass the last page's `Next`.
        #[arg(long, default_value_t = 0)]
        offset: u32,
        /// Objects per page, 1-200.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=200), default_value_t = 50)]
        limit: u32,
    },
    /// Record signals, properties and attributes of an instance, or read the record.
    Watch {
        #[command(flatten)]
        bridge: Bridge,
        /// Instance names as a JSON array, or `-` for stdin. Without it, reads the record.
        #[arg(long, conflicts_with_all = ["stop", "since", "limit"])]
        path: Option<String>,
        /// Signal to record; repeatable.
        #[arg(long, requires = "path")]
        signal: Vec<String>,
        /// Property whose changes to record; repeatable.
        #[arg(long, requires = "path")]
        property: Vec<String>,
        /// Attribute whose changes to record; repeatable.
        #[arg(long, requires = "path")]
        attribute: Vec<String>,
        /// Disconnect every listener, then read the record.
        #[arg(long)]
        stop: bool,
        /// Read events after this index; pass the last page's `Next`.
        #[arg(long)]
        since: Option<u64>,
        /// Events per page, 1-200.
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=200))]
        limit: Option<u32>,
    },
}

fn plain_id(text: &str, limit: usize) -> bool {
    (1..=limit).contains(&text.len())
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

fn session_id(text: &str) -> std::result::Result<String, String> {
    if !plain_id(text, 48) {
        return Err("use 1-48 ASCII letters, digits, underscores or hyphens".into());
    }
    Ok(text.to_string())
}

fn request_id(text: &str) -> std::result::Result<String, String> {
    if !plain_id(text, 64) {
        return Err("pass the RequestId an invoke or run returned".into());
    }
    Ok(text.to_string())
}

fn wait_seconds(text: &str) -> std::result::Result<f64, String> {
    text.parse()
        .ok()
        .filter(|s| (0.0..=30.0).contains(s))
        .ok_or_else(|| "use 0-30 seconds so the connector call stays short".into())
}

/// Luau that waits up to `wait` seconds while `condition` holds; `step` runs after each pause.
fn wait_code(wait: f64, condition: &str, step: &str) -> String {
    format!("local Deadline = os.clock() + {wait}\nwhile {condition} and os.clock() < Deadline do\n    task.wait(0.05)\n{step}end\n")
}

/// Waits for `Call` to end and returns it.
fn call_code(wait: f64) -> String {
    wait_code(
        wait,
        "Call.Status == \"Running\"",
        "    Call = Root.Command:Invoke({Action = \"Result\", Session = Session, RequestId = Call.RequestId})\n",
    ) + "return Call\n"
}

/// Waits for the patch or undo in `Request` to end and returns its outcome.
fn mutation_code(wait: f64, candidate: &str) -> String {
    wait_code(wait, "Root:GetAttribute(\"Status\") == \"Pending\"", "")
        + &format!("local Done = Root.Command:Invoke({{Action = \"Status\", Target = Target, Session = Session}})\nreturn {{RequestId = Request.RequestId, Accepted = Result.Accepted, {candidate}Status = Done.Status, Message = Done.Message, Revision = Done.Revision, CanUndo = Done.CanUndo}}\n")
}

impl Bridge {
    /// Checks the datamodel and finds the bridge folder as `Root`, which may be nil.
    fn find(&self) -> Result<String> {
        let parent = if self.side == "Server" {
            "game:GetService(\"ServerScriptService\")"
        } else {
            "game:GetService(\"Players\").LocalPlayer:WaitForChild(\"PlayerScripts\", 5)"
        };
        Ok(format!(
            "{}local Parent = {parent}\nassert(Parent, \"Runtime container missing\")\nlocal Session = {}\nlocal Root = Parent:FindFirstChild({})\n",
            side_guard(&self.side)?,
            literal(&self.session),
            literal(&format!("__HarnessHotReload_{}", self.session))
        ))
    }

    /// `find`, then refuses a side without a bridge of this session.
    fn started(&self) -> Result<String> {
        Ok(self.find()? + "assert(Root and Root:GetAttribute(\"Session\") == Session, \"Bootstrap this side first\")\n")
    }

    /// `started`, then refuses a bridge that is still booting.
    fn ready(&self) -> Result<String> {
        Ok(self.started()? + "assert(Root:GetAttribute(\"Status\") ~= \"Booting\", \"Bridge is not ready\")\n")
    }

    /// `ready`, then resolves `path` to the ModuleScript `Target`.
    fn module(&self, path: Option<&str>) -> Result<String> {
        Ok(self.ready()?
            + &target_code(path)?
            + "assert(Target:IsA(\"ModuleScript\"), \"Target must be a ModuleScript\")\n")
    }

    fn deliver(&self, code: &str, judged: bool) -> Result<i32> {
        deliver(&self.windows, &self.side, code, judged, |_| {})
    }
}

fn bootstrap(bridge: &Bridge, wait: f64) -> Result<String> {
    let name = literal(&format!("__HarnessHotReload_{}", bridge.session));
    let class = if bridge.side == "Server" { "Script" } else { "LocalScript" };
    let mut out = bridge.find()?;
    out.push_str(&format!("if Root then\n    assert(Root:GetAttribute(\"Session\") == Session, \"Name collision\")\nelse\nRoot = Instance.new(\"Folder\")\nRoot.Name = {name}\nRoot:SetAttribute(\"Session\", Session)\nRoot:SetAttribute(\"Status\", \"Booting\")\nlocal function Add(Name, Source)\n    local Module = Instance.new(\"ModuleScript\")\n    Module.Name = Name\n    Module.Source = Source\n    Module.Parent = Root\nend\nlocal Command = Instance.new(\"BindableFunction\")\nCommand.Name = \"Command\"\nCommand.Parent = Root\n"));
    for (name, source) in MODULES {
        out.push_str(&format!("Add({}, {})\n", literal(name), asset(source)));
    }
    out.push_str(&format!("local Runner = Instance.new({})\nRunner.Name = \"Runner\"\nRunner.Source = {}\nRunner.Parent = Root\nRoot.Parent = Parent\nend\n", literal(class), asset(RUNNER)));
    out.push_str(&wait_code(wait, "Root:GetAttribute(\"Status\") == \"Booting\"", ""));
    out.push_str("return Root:GetAttributes()\n");
    Ok(out)
}

fn status(bridge: &Bridge, path: Option<&str>) -> Result<String> {
    if path.is_some() {
        return Ok(bridge.module(path)?
            + "return Root.Command:Invoke({Action = \"Status\", Target = Target, Session = Session})\n");
    }
    // A booting bridge has no command handler yet, and an Invoke would wait for one.
    Ok(bridge.started()? + "if Root:GetAttribute(\"Status\") == \"Booting\" then\n    return Root:GetAttributes()\nend\nreturn Root.Command:Invoke({Action = \"Status\", Session = Session})\n")
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn mutation_request(action: &str, revision: u64, id: &str) -> String {
    format!("local Request = {{\n    Action = {}, Session = Session, Target = Target,\n    ExpectedRevision = {revision}, RequestId = {},\n}}\n", literal(action), literal(id))
}

fn patch(a: &Patch, inputs: &mut Inputs) -> Result<String> {
    let path = inputs.take("--path", Some(&a.path))?;
    let source = inputs.take("--source", a.source.as_deref())?;
    let pairs = inputs.take("--pairs", a.pairs.as_deref())?;
    ensure!(a.audited, "patch requires --audited after reviewing the module and callers");
    let expected = expected_digest(Some(&a.expected_digest))?;
    let id = new_id();
    let mut out = a.bridge.module(path.as_deref())?;
    out.push_str(&mutation_request("Patch", a.revision, &id));
    out.push_str(&check(&expected));
    let candidate = match (a.mode.as_str(), source, pairs) {
        ("flat", Some(source), None) => literal(&source),
        ("singleton", None, Some(pairs)) => {
            out.push_str(&format!("local PatchCore = (function()\n{}\nend)()\nlocal Pairs = {{{}}}\nlocal LiveState = Root.Command:Invoke({{Action = \"Status\", Target = Target, Session = Session}})\nassert(LiveState.Mode == nil or LiveState.Mode == \"Singleton\", \"Target was patched in another mode\")\nlocal BaseSource = LiveState.Source or Target.Source\nlocal Patched = PatchCore.ApplyPairs(BaseSource, Pairs)\nRequest.Mode = \"Singleton\"\nRequest.Pairs = Pairs\nRequest.BaseSource = Target.Source\nRequest.PatchedSource = Patched\n", PATCH_CORE.trim_end(), pairs_code(&parse_pairs(Some(&pairs))?)));
            "Patched".to_string()
        }
        ("flat", ..) => bail!("a flat patch takes --source and no --pairs"),
        _ => bail!("a singleton patch takes --pairs and no --source"),
    };
    out.push_str(&format!("assert(Editor:GetEditorSource(Target) == Target.Source, \"Editor draft differs; inspect before retrying\")\nassert(Target.Archivable, \"Target is not Archivable\")\nlocal State = Root.Command:Invoke({{Action = \"Status\", Target = Target, Session = Session}})\nassert(State.Revision == Request.ExpectedRevision, \"Stale revision\")\nassert(State.Status ~= \"Pending\" and State.Status ~= \"TimedOut\", \"Bridge unavailable\")\nassert(State.RetainedCandidates < State.CandidateLimit, \"Candidate limit reached\")\nlocal Candidate = Target:Clone()\nfor _, Descendant in Candidate:GetDescendants() do\n    if Descendant:IsA(\"BaseScript\") then\n        Candidate:Destroy()\n        error(\"Executable descendants require a project adapter\")\n    end\nend\nCandidate.Name = {}\nCandidate:SetAttribute(\"HarnessHotReloadSession\", Session)\nCandidate.Source = {candidate}\nCandidate.Parent = Target.Parent\nRequest.Candidate = Candidate\nlocal Success, Result = pcall(function() return Root.Command:Invoke(Request) end)\nif not Success then\n    Candidate:Destroy()\n    error(Result)\nend\n", literal(&format!("__HotCandidate_{id}"))));
    out.push_str(&mutation_code(a.wait, "Candidate = Candidate:GetFullName(), "));
    Ok(out)
}

/// Files joined into one probe module. `starts` holds each file's first line in the module.
struct Probe {
    name: String,
    source: String,
    starts: Vec<(usize, String)>,
}

/// Reads one of the agent's own Luau files: project-relative and inside a dot folder, where the
/// project file guard allows it.
fn read_file(name: &str) -> Result<String> {
    let parts: Vec<Component> = Path::new(name).components().collect();
    ensure!(
        name.ends_with(".luau") && parts.iter().all(|c| matches!(c, Component::Normal(_))),
        "--file takes a project-relative .luau path without '..': {name}"
    );
    ensure!(
        parts[..parts.len() - 1]
            .iter()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.')),
        "keep probe files in a dot folder such as .harness/probes/: {name}"
    );
    fs::read_to_string(name).map_err(|e| anyhow!("cannot read --file {name}: {e}"))
}

impl Probe {
    /// Joins `files` in order in one function whose first line binds `Config`.
    fn new(id: &str, config: &Value, files: &[String]) -> Result<Self> {
        let mut source = format!(
            "local m = {{}} function m.Run() local Config = {}\n",
            luau_value(config)
        );
        let mut starts = Vec::new();
        for file in files {
            starts.push((source.matches('\n').count() + 1, file.clone()));
            source.push_str(&read_file(file)?);
            if !source.ends_with('\n') {
                source.push('\n');
            }
        }
        source.push_str("end\nreturn m\n");
        Ok(Self {
            name: format!("__HotRun_{id}"),
            source,
            starts,
        })
    }

    /// `text` with each line of the probe module named by its file and line there.
    fn locate(&self, text: &str) -> String {
        let place = Regex::new(&format!(r#"[^\s\["']*{}:(\d+)"#, self.name)).unwrap();
        place
            .replace_all(text, |found: &regex::Captures| {
                let line: usize = found[1].parse().unwrap_or(0);
                match self.starts.iter().rev().find(|(start, _)| *start <= line) {
                    Some((start, file)) => format!("{file}:{}", line - start + 1),
                    None => found[0].to_string(),
                }
            })
            .into_owned()
    }
}

fn run_files(bridge: &Bridge, files: &[String], config: Option<&str>, wait: f64) -> Result<i32> {
    let config = Inputs { stdin_taken: false }.take("--config", config)?;
    let config: Value = serde_json::from_str(config.as_deref().unwrap_or("{}"))
        .map_err(|e| anyhow!("--config must be JSON: {e}"))?;
    let id = new_id();
    let probe = Probe::new(&id, &config, files)?;
    let mut out = bridge.ready()?;
    out.push_str(&format!("local Module = Instance.new(\"ModuleScript\")\nModule.Name = {}\nModule.Source = {}\nModule.Parent = Root\nlocal Request = {{\n    Action = \"Invoke\", Session = Session, Target = Module, RequestId = {},\n    Member = \"Run\", Method = false, Args = {{}}, ArgCount = 0,\n}}\nlocal Success, Call = pcall(function() return Root.Command:Invoke(Request) end)\nif not Success then\n    Module:Destroy()\n    error(Call)\nend\n", literal(&probe.name), asset(&probe.source), literal(&id)));
    out.push_str(&call_code(wait));
    deliver(&bridge.windows, &bridge.side, &out, true, |reply| {
        if let Some(message) = reply["Message"].as_str() {
            reply["Message"] = Value::String(probe.locate(message));
        }
    })
}

fn names(items: &[String]) -> String {
    let items: Vec<String> = items.iter().map(|s| literal(s)).collect();
    format!("{{{}}}", items.join(", "))
}

/// Runs one `studio reload` action.
pub(super) fn run(a: Reload) -> Result<i32> {
    let mut inputs = Inputs { stdin_taken: false };
    match a.action {
        Action::Bootstrap { bridge, wait } => bridge.deliver(&bootstrap(&bridge, wait)?, false),
        Action::Status { bridge, path } => {
            let path = inputs.take("--path", path.as_deref())?;
            bridge.deliver(&status(&bridge, path.as_deref())?, false)
        }
        Action::Patch(a) => a.bridge.deliver(&patch(&a, &mut inputs)?, true),
        Action::Undo { bridge, path, revision, wait } => {
            let path = inputs.take("--path", Some(&path))?;
            let code = bridge.module(path.as_deref())?
                + &mutation_request("Undo", revision, &new_id())
                + "local Result = Root.Command:Invoke(Request)\n"
                + &mutation_code(wait, "");
            bridge.deliver(&code, true)
        }
        Action::Invoke { bridge, request: Some(id), wait, .. } => {
            let code = bridge.ready()?
                + &format!("local Call = Root.Command:Invoke({{Action = \"Result\", Session = Session, RequestId = {}}})\n", literal(&id))
                + &call_code(wait);
            bridge.deliver(&code, true)
        }
        Action::Invoke { bridge, path, member, wait, .. } => {
            let path = inputs.take("--path", path.as_deref())?;
            let code = bridge.module(path.as_deref())?
                + &format!("local Request = {{\n    Action = \"Invoke\", Session = Session, Target = Target, RequestId = {},\n    {},\n}}\nlocal Call = Root.Command:Invoke(Request)\n", literal(&new_id()), member_code(&member, &mut inputs)?)
                + &call_code(wait);
            bridge.deliver(&code, true)
        }
        Action::Run { bridge, file, config, wait } => {
            run_files(&bridge, &file, config.as_deref(), wait)
        }
        Action::Gui { bridge, filter, offset, limit } => {
            ensure!(bridge.side == "Client", "gui lists what a player sees; use --side Client");
            let code = bridge.ready()?
                + &format!("return Root.Command:Invoke({{Action = \"Gui\", Session = Session, Filter = {}, Offset = {offset}, Limit = {limit}}})\n", literal(filter.as_deref().unwrap_or("")));
            bridge.deliver(&code, false)
        }
        Action::Watch { bridge, path: Some(path), signal, property, attribute, .. } => {
            ensure!(
                signal.len() + property.len() + attribute.len() > 0,
                "watch --path needs a --signal, --property or --attribute"
            );
            let path = inputs.take("--path", Some(&path))?;
            let code = bridge.ready()?
                + &target_code(path.as_deref())?
                + &format!("return Root.Command:Invoke({{Action = \"Watch\", Session = Session, Target = Target, Signals = {}, Properties = {}, Attributes = {}}})\n", names(&signal), names(&property), names(&attribute));
            bridge.deliver(&code, false)
        }
        Action::Watch { bridge, stop, since, limit, .. } => {
            let code = bridge.ready()?
                + &format!("return Root.Command:Invoke({{Action = \"Watch\", Session = Session, Stop = {stop}, Since = {}, Limit = {}}})\n", since.unwrap_or(0), limit.unwrap_or(100));
            bridge.deliver(&code, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_lines_map_back_to_their_files() {
        let probe = Probe {
            name: "__HotRun_1".into(),
            source: String::new(),
            starts: vec![(2, ".p/a.luau".into()), (5, ".p/b.luau".into())],
        };
        assert_eq!(
            probe.locate("ServerScriptService.X.__HotRun_1:4: boom, __HotRun_1:5 then __HotRun_1:1"),
            ".p/a.luau:3: boom, .p/b.luau:1 then __HotRun_1:1"
        );
    }
}
