use anyhow::{anyhow, bail, ensure, Result};
use clap::Parser;
use std::{
    ffi::OsString,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use crate::source::{Scope, SourceCache};
use crate::source_digest::{digest, valid_digest};
use crate::studio_link::BatchEntry;
use crate::studio_write::{commit, escape_segment, StudioTarget};

/// `studio reload <action>` and `studio source snapshot`: Luau printed to stdout for the agent
/// to run through `execute_luau`. Text inputs are inline values or `-` for stdin; no script
/// source is read from or written to disk.
#[derive(Parser)]
struct Generate {
    action: String,
    #[arg(long)]
    side: String,
    /// Target instance names as a JSON array, or `-` to read it from stdin.
    #[arg(long)]
    path: Option<String>,
    /// Flat patch candidate source, or `-` to read it from stdin.
    #[arg(long)]
    source: Option<String>,
    /// Digest (`fnv1a32:<hex>:<len>`) the target's stored source must have.
    #[arg(long)]
    expected_digest: Option<String>,
    #[arg(long)]
    session: Option<String>,
    #[arg(long)]
    revision: Option<i64>,
    #[arg(long)]
    audited: bool,
    /// Patch mode: `flat` replaces a flat export table, `singleton` rebinds functions.
    #[arg(long, default_value = "flat")]
    mode: String,
    /// Singleton find-and-replace pairs: a JSON array of `{"find", "replace"}` objects, or `-`
    /// to read it from stdin.
    #[arg(long)]
    pairs: Option<String>,
    /// Invoke: the function to call on the live module as `module:name(...)`.
    #[arg(long, conflicts_with = "function")]
    method: Option<String>,
    /// Invoke: the function to call on the live module as `module.name(...)`.
    #[arg(long)]
    function: Option<String>,
    /// Invoke: call arguments as a JSON array, or `-` to read it from stdin.
    #[arg(long)]
    args: Option<String>,
    /// Invoke and result: seconds to wait for a running call, 0-30.
    #[arg(long)]
    wait: Option<f64>,
    /// Result: the RequestId an invoke returned.
    #[arg(long)]
    request: Option<String>,
}

/// `studio source persist`: one batch-writer commit in stopped Edit, guarded by the digest.
#[derive(Parser)]
struct Persist {
    /// Target instance names as a JSON array, or `-` to read it from stdin.
    #[arg(long)]
    path: String,
    /// Digest the stored source must still have when the commit runs.
    #[arg(long)]
    expected_digest: String,
    /// The accepted source, or `-` to read it from stdin.
    #[arg(long, conflicts_with = "pairs")]
    source: Option<String>,
    /// Find-and-replace pairs applied to the current Studio source, or `-` for stdin.
    #[arg(long)]
    pairs: Option<String>,
}

/// Resolves inline values and `-` (stdin). Only one input of a command may read stdin.
struct Inputs {
    stdin_taken: bool,
}

impl Inputs {
    fn take(&mut self, name: &str, value: Option<&str>) -> Result<Option<String>> {
        match value {
            Some("-") => {
                ensure!(!self.stdin_taken, "only one input may read stdin; {name} cannot");
                self.stdin_taken = true;
                let mut text = String::new();
                std::io::stdin()
                    .read_to_string(&mut text)
                    .map_err(|e| anyhow!("{name} - must be UTF-8 on stdin: {e}"))?;
                Ok(Some(text))
            }
            other => Ok(other.map(str::to_string)),
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    find: String,
    replace: String,
}

const PAIRS_USAGE: &str =
    "--pairs must be a JSON array of 1-64 {\"find\", \"replace\"} objects with nonempty find";

fn parse_pairs(text: Option<&str>) -> Result<Vec<Pair>> {
    let pairs: Vec<Pair> =
        serde_json::from_str(text.ok_or_else(|| anyhow!("{PAIRS_USAGE}"))?)
            .map_err(|_| anyhow!("{PAIRS_USAGE}"))?;
    if pairs.is_empty() || pairs.len() > 64 || pairs.iter().any(|p| p.find.is_empty()) {
        bail!("{PAIRS_USAGE}")
    }
    Ok(pairs)
}

fn pairs_code(pairs: &[Pair]) -> String {
    pairs
        .iter()
        .map(|p| format!("{{Find = {}, Replace = {}}}", literal(&p.find), literal(&p.replace)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `PatchCore.ApplyPairs` in Rust: pairs apply in order and each find must match exactly once
/// in the current text, overlapping matches included.
fn apply_pairs(source: &str, pairs: &[Pair]) -> Result<String> {
    let mut text = source.to_string();
    for (index, pair) in pairs.iter().enumerate() {
        let n = index + 1;
        let first = text
            .find(&pair.find)
            .ok_or_else(|| anyhow!("Pair {n} matches zero times; refusing patch"))?;
        let needle = pair.find.as_bytes();
        let again = text.as_bytes()[first + 1..]
            .windows(needle.len())
            .any(|w| w == needle);
        ensure!(!again, "Pair {n} matches several times; refusing patch");
        text.replace_range(first..first + pair.find.len(), &pair.replace);
    }
    Ok(text)
}

fn expected_digest(value: Option<&str>) -> Result<String> {
    match value {
        Some(d) if valid_digest(d) => Ok(d.to_string()),
        _ => bail!("--expected-digest must be a source digest (fnv1a32:<8 hex>:<length>) from `studio source snapshot`"),
    }
}

fn literal(s: &str) -> String {
    let mut out = String::from("\"");
    for b in s.bytes() {
        if b < 32 || b > 126 || b == b'"' || b == b'\\' {
            out.push_str(&format!("\\{b:03}"));
        } else {
            out.push(b as char);
        }
    }
    out.push('"');
    out
}
fn side_guard(side: &str) -> Result<String> {
    let mut out = "local RunService = game:GetService(\"RunService\")\nassert(RunService:IsStudio(), \"Studio only\")\n".to_string();
    match side {
        "Edit" => out.push_str("assert(not RunService:IsRunning(), \"Select stopped Edit\")\n"),
        "Server" | "Client" => out.push_str(&format!(
            "assert(RunService:IsRunning() and RunService:Is{side}(), \"Select running {side}\")\n"
        )),
        _ => bail!("Select Edit, Server or Client"),
    };
    Ok(out)
}
const PATH_USAGE: &str = "--path must be a JSON array of nonempty instance names";
fn path_names(path: Option<&str>) -> Result<Vec<String>> {
    let items: Vec<String> = serde_json::from_str(path.ok_or_else(|| anyhow!("{PATH_USAGE}"))?)
        .map_err(|_| anyhow!("{PATH_USAGE}"))?;
    if items.is_empty() || items.iter().any(|s| s.is_empty()) {
        bail!("{PATH_USAGE}");
    }
    Ok(items)
}
fn target_code(path: Option<&str>) -> Result<String> {
    let items = path_names(path)?;
    Ok(format!("local Target = game\nfor _, Segment in {{{}}} do\n    local Match\n    for _, Child in Target:GetChildren() do\n        if Child.Name == Segment then\n            assert(not Match, \"Ambiguous path segment: \" .. Segment)\n            Match = Child\n        end\n    end\n    assert(Match, \"Missing path segment: \" .. Segment)\n    Target = Match\nend\n", items.iter().map(|s|literal(s)).collect::<Vec<_>>().join(", ")))
}
/// FNV-1a 32 with CRLF read as LF; the Luau twin of `source_digest::digest`.
const DIGEST_LUAU: &str = "local function Digest(Source)\n    local Text = (string.gsub(Source, \"\\r\\n\", \"\\n\"))\n    local Hash = 2166136261\n    for Start = 1, #Text, 1024 do\n        for _, Byte in {string.byte(Text, Start, math.min(Start + 1023, #Text))} do\n            Hash = bit32.bxor(Hash, Byte)\n            Hash = (bit32.lshift(Hash, 24) + Hash * 403) % 4294967296\n        end\n    end\n    return string.format(\"fnv1a32:%08x:%d\", Hash, #Text)\nend\n";
fn check(expected: &str) -> String {
    format!("local Editor = game:GetService(\"ScriptEditorService\")\n{DIGEST_LUAU}local ExpectedDigest = {}\nassert(Digest(Target.Source) == ExpectedDigest, \"Stored source changed; inspect before retrying\")\n", literal(expected))
}
const ARGS_USAGE: &str = "--args must be a JSON array of call arguments";
/// A JSON value as a Luau literal; `null` becomes `nil`.
fn luau_value(value: &serde_json::Value) -> String {
    use serde_json::Value;
    match value {
        Value::Null => "nil".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => literal(s),
        Value::Array(items) => format!(
            "{{{}}}",
            items.iter().map(luau_value).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("[{}] = {}", literal(k), luau_value(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}
/// Call arguments keyed by position, so `nil` arguments survive the BindableFunction.
fn args_code(text: Option<&str>) -> Result<String> {
    let items: Vec<serde_json::Value> = match text {
        None => Vec::new(),
        Some(text) => serde_json::from_str(text).map_err(|_| anyhow!("{ARGS_USAGE}"))?,
    };
    let keyed = items
        .iter()
        .enumerate()
        .map(|(i, v)| format!("[\"{}\"] = {}", i + 1, luau_value(v)))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!("Args = {{{keyed}}}, ArgCount = {}", items.len()))
}
fn wait_code(wait: Option<f64>) -> Result<String> {
    let wait = wait.unwrap_or(5.0);
    ensure!(
        (0.0..=30.0).contains(&wait),
        "--wait must be 0-30 seconds so the connector call stays short"
    );
    Ok(format!("local Deadline = os.clock() + {wait}\nwhile Call.Status == \"Running\" and os.clock() < Deadline do\n    task.wait(0.05)\n    Call = Root.Command:Invoke({{Action = \"Result\", Session = Session, RequestId = Call.RequestId}})\nend\nreturn Call\n"))
}
fn asset(s: &str) -> String {
    if s.contains('\r') {
        return literal(s);
    }
    let mut eq = "=".to_string();
    while s.contains(&format!("]{eq}]")) {
        eq.push('=')
    }
    format!("[{eq}[\n{s}]{eq}]")
}
fn generate(a: Generate, reload: bool) -> Result<i32> {
    let mut inputs = Inputs { stdin_taken: false };
    let path_text = inputs.take("--path", a.path.as_deref())?;
    let source_text = inputs.take("--source", a.source.as_deref())?;
    let pairs_text = inputs.take("--pairs", a.pairs.as_deref())?;
    let args_text = inputs.take("--args", a.args.as_deref())?;
    let calling = a.action == "invoke" || a.action == "result";
    if !calling
        && (a.method.is_some()
            || a.function.is_some()
            || a.args.is_some()
            || a.wait.is_some()
            || a.request.is_some())
    {
        bail!("--method, --function, --args, --wait and --request belong to reload invoke and result")
    }
    if calling
        && (a.source.is_some()
            || a.pairs.is_some()
            || a.expected_digest.is_some()
            || a.revision.is_some()
            || a.audited
            || a.mode != "flat")
    {
        bail!("invoke takes --path, --method or --function, --args and --wait; result takes --request and --wait")
    }
    let mut out = side_guard(&a.side)?;
    if !reload {
        if a.action != "snapshot" {
            bail!("Unknown source action; persist runs through the batch writer with --studio-id")
        }
        if a.source.is_some() || a.pairs.is_some() || a.expected_digest.is_some() {
            bail!("snapshot takes only --side and --path")
        }
        out.push_str(&target_code(path_text.as_deref())?);
        out.push_str(
            "assert(Target:IsA(\"LuaSourceContainer\"), \"Target must contain source\")\n",
        );
        out.push_str(&format!("local Editor = game:GetService(\"ScriptEditorService\")\n{DIGEST_LUAU}local Stored = Target.Source\nlocal Draft = Editor:GetEditorSource(Target)\nreturn {{Path = Target:GetFullName(), StoredDigest = Digest(Stored), EditorDigest = Digest(Draft), DraftMatches = Draft == Stored}}\n"));
    } else {
        let session = a.session.as_deref().unwrap_or("");
        if session.is_empty()
            || session.len() > 48
            || !session
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        {
            bail!("--session must be 1-48 ASCII letters, digits, underscores or hyphens")
        }
        if a.side != "Server" && a.side != "Client" {
            bail!("Reload requires Server or Client")
        }
        let parent = if a.side == "Server" {
            "game:GetService(\"ServerScriptService\")"
        } else {
            "game:GetService(\"Players\").LocalPlayer:WaitForChild(\"PlayerScripts\", 5)"
        };
        let name = literal(&format!("__HarnessHotReload_{session}"));
        out.push_str(&format!("local Parent = {parent}\nassert(Parent, \"Runtime container missing\")\nlocal Session = {}\nlocal Root = Parent:FindFirstChild({name})\n",literal(session)));
        if a.action == "bootstrap" {
            let core = asset(include_str!("../tools/hot_reload/PatchCore.luau"));
            let bridge = asset(include_str!("../tools/hot_reload/Bridge.server.luau"));
            let class = literal(if a.side == "Server" {
                "Script"
            } else {
                "LocalScript"
            });
            out.push_str(&format!("if Root then\n    assert(Root:GetAttribute(\"Session\") == Session, \"Name collision\")\n    return Root:GetAttributes()\nend\nRoot = Instance.new(\"Folder\")\nRoot.Name = {name}\nRoot:SetAttribute(\"Session\", Session)\nRoot:SetAttribute(\"Status\", \"Booting\")\nlocal Core = Instance.new(\"ModuleScript\")\nCore.Name = \"PatchCore\"\nCore.Source = {core}\nCore.Parent = Root\nlocal Command = Instance.new(\"BindableFunction\")\nCommand.Name = \"Command\"\nCommand.Parent = Root\nlocal Runner = Instance.new({class})\nRunner.Name = \"Runner\"\nRunner.Source = {bridge}\nRunner.Parent = Root\nRoot.Parent = Parent\nreturn Root:GetAttributes()\n"));
        } else {
            out.push_str("assert(Root and Root:GetAttribute(\"Session\") == Session, \"Bootstrap this side first\")\n");
            if a.action == "poll" {
                out.push_str("return Root:GetAttributes()\n");
            } else if a.action == "result" {
                ensure!(a.path.is_none(), "result takes --request, not --path");
                let request = a.request.as_deref().unwrap_or("");
                ensure!(
                    !request.is_empty()
                        && request.len() <= 64
                        && request
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'),
                    "--request must be the RequestId an invoke returned"
                );
                out.push_str(&format!("local Call = Root.Command:Invoke({{Action = \"Result\", Session = Session, RequestId = {}}})\n", literal(request)));
                out.push_str(&wait_code(a.wait)?);
            } else {
                out.push_str("assert(Root:GetAttribute(\"Status\") ~= \"Booting\", \"Bridge is not ready\")\n");
                out.push_str(&target_code(path_text.as_deref())?);
                out.push_str(
                    "assert(Target:IsA(\"ModuleScript\"), \"Target must be a ModuleScript\")\n",
                );
                if a.action == "status" {
                    out.push_str("return Root.Command:Invoke({Action = \"Status\", Target = Target, Session = Session})\n");
                } else if a.action == "invoke" {
                    ensure!(a.request.is_none(), "invoke makes its own RequestId; --request is for result");
                    let (member, method) = match (&a.method, &a.function) {
                        (Some(name), None) => (name, true),
                        (None, Some(name)) => (name, false),
                        _ => bail!("invoke requires one of --method or --function"),
                    };
                    ensure!(
                        !member.is_empty() && member.len() <= 200,
                        "--method or --function must name a module function"
                    );
                    let id = uuid::Uuid::new_v4().simple().to_string();
                    out.push_str(&format!("local Request = {{\n    Action = \"Invoke\", Session = Session, Target = Target, RequestId = {},\n    Member = {}, Method = {method}, {},\n}}\nlocal Call = Root.Command:Invoke(Request)\n", literal(&id), literal(member), args_code(args_text.as_deref())?));
                    out.push_str(&wait_code(a.wait)?);
                } else {
                    if a.action != "patch" && a.action != "undo" {
                        bail!("Unknown reload action")
                    }
                    let revision = a.revision.filter(|r| *r >= 0).ok_or_else(|| {
                        anyhow!("--revision must be the current nonnegative target revision")
                    })?;
                    let id = uuid::Uuid::new_v4().simple().to_string();
                    let action = if a.action == "patch" { "Patch" } else { "Undo" };
                    out.push_str(&format!("local Request = {{\n    Action = {}, Session = Session, Target = Target,\n    ExpectedRevision = {revision}, RequestId = {},\n}}\n",literal(action),literal(&id)));
                    if a.action == "undo" {
                        out.push_str("return Root.Command:Invoke(Request)\n");
                    } else {
                        let singleton = match a.mode.as_str() {
                            "flat" => false,
                            "singleton" => true,
                            _ => bail!("--mode must be flat or singleton"),
                        };
                        if singleton {
                            if a.pairs.is_none() || a.source.is_some() || a.expected_digest.is_none() || !a.audited {
                                bail!("singleton patch requires --pairs, --expected-digest and --audited, and no --source")
                            }
                        } else if a.source.is_none() || a.expected_digest.is_none() || !a.audited || a.pairs.is_some() {
                            bail!("patch requires --source, --expected-digest and --audited after reviewing the module and callers")
                        }
                        let expected = expected_digest(a.expected_digest.as_deref())?;
                        let pairs = if singleton {
                            Some(pairs_code(&parse_pairs(pairs_text.as_deref())?))
                        } else {
                            None
                        };
                        out.push_str(&check(&expected));
                        let candidate_source = match &pairs {
                            Some(pairs) => {
                                out.push_str(&format!("local PatchCore = (function()\n{}\nend)()\nlocal Pairs = {{{pairs}}}\nlocal LiveState = Root.Command:Invoke({{Action = \"Status\", Target = Target, Session = Session}})\nassert(LiveState.Mode == nil or LiveState.Mode == \"Singleton\", \"Target was patched in another mode\")\nlocal BaseSource = LiveState.Source or Target.Source\nlocal Patched = PatchCore.ApplyPairs(BaseSource, Pairs)\nRequest.Mode = \"Singleton\"\nRequest.Pairs = Pairs\nRequest.BaseSource = Target.Source\nRequest.PatchedSource = Patched\n", include_str!("../tools/hot_reload/PatchCore.luau").trim_end()));
                                "Patched".to_string()
                            }
                            None => literal(source_text.as_deref().unwrap_or_default()),
                        };
                        out.push_str(&format!("assert(Editor:GetEditorSource(Target) == Target.Source, \"Editor draft differs; inspect before retrying\")\nassert(Target.Archivable, \"Target is not Archivable\")\nlocal State = Root.Command:Invoke({{Action = \"Status\", Target = Target, Session = Session}})\nassert(State.Revision == Request.ExpectedRevision, \"Stale revision\")\nassert(State.Status ~= \"Pending\" and State.Status ~= \"TimedOut\", \"Bridge unavailable\")\nassert(State.RetainedCandidates < State.CandidateLimit, \"Candidate limit reached\")\nlocal Candidate = Target:Clone()\nfor _, Descendant in Candidate:GetDescendants() do\n    if Descendant:IsA(\"BaseScript\") then\n        Candidate:Destroy()\n        error(\"Executable descendants require a project adapter\")\n    end\nend\nCandidate.Name = {}\nCandidate:SetAttribute(\"HarnessHotReloadSession\", Session)\nCandidate.Source = {}\nCandidate.Parent = Target.Parent\nRequest.Candidate = Candidate\nlocal Success, Result = pcall(function() return Root.Command:Invoke(Request) end)\nif not Success then\n    Candidate:Destroy()\n    error(Result)\nend\nreturn {{RequestId = Request.RequestId, Candidate = Candidate:GetFullName(), Accepted = Result.Accepted}}\n",literal(&format!("__HotCandidate_{id}")),candidate_source));
                    }
                }
            }
        }
    }
    print!("{out}");
    Ok(0)
}

/// Persists accepted source through the batch writer: one `apply_batch` commit whose digest
/// check refuses the write when Studio's stored source no longer has `--expected-digest`.
/// With `--pairs` the current source is read into memory first and the pairs apply to it.
fn persist(target: Option<StudioTarget>, a: Persist) -> Result<i32> {
    let mut inputs = Inputs { stdin_taken: false };
    let path_text = inputs.take("--path", Some(&a.path))?;
    let source_text = inputs.take("--source", a.source.as_deref())?;
    let pairs_text = inputs.take("--pairs", a.pairs.as_deref())?;
    let Some(target) = target else {
        println!("persist: REFUSED\n\npersist writes through the batch writer; pass --studio-id <id>");
        return Ok(2);
    };
    let instance_path = path_names(path_text.as_deref())?
        .iter()
        .map(|s| escape_segment(s))
        .collect::<Vec<_>>()
        .join("/");
    let expected = expected_digest(Some(&a.expected_digest))?;
    let pairs = match (&source_text, &pairs_text) {
        (Some(_), None) => None,
        (None, Some(text)) => Some(parse_pairs(Some(text))?),
        _ => bail!("persist requires exactly one of --source or --pairs"),
    };
    let mut rpc = match target.connect() {
        Ok(rpc) => rpc,
        Err(e) => {
            println!("persist: UNAVAILABLE\n\n{e}");
            return Ok(3);
        }
    };
    let new_text = match pairs {
        None => source_text.unwrap_or_default(),
        Some(pairs) => {
            let set = match rpc.read_sources(
                &Scope::Roots(vec![instance_path.clone()]),
                &mut SourceCache::new(),
            ) {
                Ok(set) => set,
                Err(e) => {
                    println!("persist: UNAVAILABLE\n\n{e}");
                    return Ok(3);
                }
            };
            let matches: Vec<_> = set
                .entries
                .iter()
                .filter(|e| e.instance_path == instance_path)
                .collect();
            let [entry] = matches.as_slice() else {
                println!(
                    "persist: REFUSED\n\n{instance_path}: {} scripts at this path",
                    matches.len()
                );
                return Ok(2);
            };
            if entry.digest != expected {
                println!(
                    "persist: REFUSED\n\n{instance_path}: digest-mismatch (Studio has {}); take a fresh snapshot",
                    entry.digest
                );
                return Ok(2);
            }
            match apply_pairs(&entry.text, &pairs) {
                Ok(text) => text,
                Err(e) => {
                    println!("persist: REFUSED\n\n{instance_path}: {e}");
                    return Ok(2);
                }
            }
        }
    };
    let batch = [BatchEntry {
        instance_path: instance_path.clone(),
        expected_digest: Some(expected),
        new_text,
        create: None,
    }];
    let written = digest(batch[0].new_text.as_bytes());
    match commit(&mut rpc, &batch) {
        Ok(_) => {
            drop(rpc);
            // The same checks the multi_edit hook runs; the commit stands whatever they find.
            let checks = std::env::current_dir()
                .map_err(anyhow::Error::from)
                .and_then(|root| {
                    crate::checks::studio::check_written(
                        &root,
                        &target,
                        std::slice::from_ref(&instance_path),
                    )
                })
                .map(|report| {
                    serde_json::json!({"status": report["status"], "summary": report["summary"],
                                       "lsp": report["lsp"]["status"], "source": report["source"]})
                })
                .unwrap_or_else(|e| {
                    serde_json::json!({"status": "unavailable", "error": format!("{e:#}")})
                });
            println!(
                "{}",
                serde_json::json!({"status": "committed", "path": instance_path, "digest": written,
                                   "checks": checks})
            );
            Ok(0)
        }
        Err(e) => {
            println!("persist: REFUSED\n\n{e}");
            Ok(2)
        }
    }
}

pub fn run(args: &[OsString]) -> Result<i32> {
    let (cmd, rest) = args
        .split_first()
        .ok_or_else(|| anyhow!("missing studio command"))?;
    match cmd.to_str().unwrap_or("") {
        "source" if rest.first().is_some_and(|a| a == "persist") => {
            let mut rest = rest[1..].to_vec();
            let target = StudioTarget::take_from(&mut rest)?;
            let mut argv = vec![OsString::from("studio source persist")];
            argv.extend(rest);
            match Persist::try_parse_from(argv) {
                Ok(a) => persist(target, a),
                Err(e) => {
                    e.print()?;
                    Ok(2)
                }
            }
        }
        "source" | "reload" => {
            let mut argv = vec![OsString::from("studio")];
            argv.extend_from_slice(rest);
            match Generate::try_parse_from(argv) {
                Ok(a) => generate(a, cmd == "reload"),
                Err(e) => {
                    e.print()?;
                    Ok(2)
                }
            }
        }
        "clean" => clean(rest),
        "map" => map(rest),
        "census" => census(rest),
        "boot" => boot(rest),
        "output" => output(rest),
        "artifact" => artifact(rest),
        "organize" => crate::organize::run(rest),
        "session" => crate::studio_session::run_session(rest),
        "wait" => crate::studio_session::run_wait(rest),
        "sessions" => crate::studio_session::run_sessions(rest),
        "window" => crate::studio_session::run_window(rest),
        "backup" | "checkpoint" | "models" | "attributes" => {
            crate::studio_tree::run(cmd.to_str().unwrap_or(""), rest)
        }
        _ => bail!("unknown studio command: {}", cmd.to_string_lossy()),
    }
}

use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub use crate::studio_link::StudioRpc;
use crate::studio_link::MCP_REMEDY;

pub const UNIVERSE_LUAU:&str = "\nlocal AssetService = game:GetService(\"AssetService\")\nlocal pages = AssetService:GetGamePlacesAsync()\nlocal out = {}\nwhile true do\n\tfor _, place in pages:GetCurrentPage() do\n\t\ttable.insert(out, place.PlaceId .. \"|\" .. place.Name)\n\tend\n\tif pages.IsFinished then break end\n\tpages:AdvanceToNextPageAsync()\nend\nreturn \"<<PLACES \" .. #out .. \"\\n\" .. table.concat(out, \"\\n\") .. \"\\nPLACES>>\"\n";
fn records(response: &str, tag: &str, cause: &str) -> Result<Vec<String>> {
    let re = Regex::new(&format!(r"(?s)<<{} (\d+)\n(.*?){}>>", tag, tag)).unwrap();
    let c = re
        .captures(response)
        .ok_or_else(|| anyhow!("{cause}-unparseable: sentinels missing; rerun"))?;
    let rows = c[2]
        .lines()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    let count = c[1].parse::<usize>()?;
    if rows.len() != count {
        bail!(
            "{cause}-truncated: expected {count} records, got {}",
            rows.len()
        )
    }
    Ok(rows)
}
pub fn parse_universe(response: &str) -> Result<BTreeMap<u64, String>> {
    let mut out = BTreeMap::new();
    for row in records(response, "PLACES", "universe")? {
        let (id, name) = row.split_once('|').unwrap_or((&row, ""));
        out.insert(
            id.parse()
                .map_err(|_| anyhow!("universe-unparseable: {MCP_REMEDY}"))?,
            name.to_string(),
        );
    }
    Ok(out)
}
const BEGIN: &str = "<!-- BEGIN rblx-harness project guidance -->";
const END: &str = "<!-- END rblx-harness project guidance -->";
fn guidance(text: &str) -> Result<(usize, usize)> {
    let b = text.match_indices(BEGIN).collect::<Vec<_>>();
    let e = text.match_indices(END).collect::<Vec<_>>();
    if b.is_empty() && e.is_empty() {
        return Ok((0, text.len()));
    }
    if b.len() != 1 || e.len() != 1 || e[0].0 < b[0].0 {
        bail!("AGENTS.md has malformed harness guidance markers")
    }
    Ok((b[0].0 + BEGIN.len(), e[0].0))
}
fn places_span(text: &str) -> Option<(usize, usize)> {
    let start = Regex::new(r"(?m)^## places\s*\n")
        .unwrap()
        .find(text)?
        .start();
    let after = start + text[start..].find('\n')? + 1;
    let end = Regex::new(r"(?m)^(?:#{1,2} |<!-- END)")
        .unwrap()
        .find(&text[after..])
        .map(|m| after + m.start())
        .unwrap_or(text.len());
    Some((start, end))
}
/// Whether AGENTS.md at `path` exists and has a `## places` block.
pub fn has_places_block(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|text| {
        guidance(&text).is_ok_and(|(b, e)| places_span(&text[b..e]).is_some())
    })
}
pub fn read_places_block(path: &Path) -> Result<BTreeMap<String, u64>> {
    let text = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e.into()),
    };
    let (b, e) = guidance(&text)?;
    let mut result = BTreeMap::new();
    if let Some((s, t)) = places_span(&text[b..e]) {
        for line in text[b + s..b + t].lines().skip(1) {
            if let Some((name, id)) = line.trim().split_once('|') {
                if let Ok(pid) = id.parse() {
                    result.insert(name.to_string(), pid);
                }
            }
        }
    }
    Ok(result)
}
/// Rewrites the `## places` block as `Name|PlaceId` lines; `- Name` lines of places that stay
/// unmapped are kept after them.
pub fn write_places_block(path: &Path, mapping: &BTreeMap<String, u64>) -> Result<()> {
    let text = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let (b, e) = guidance(&text)?;
    let section = &text[b..e];
    let mut lines: Vec<String> = mapping.iter().map(|(n, p)| format!("{n}|{p}")).collect();
    if let Some((s, t)) = places_span(section) {
        for line in section[s..t].lines().skip(1) {
            if let Some(name) = line.trim().strip_prefix("- ") {
                if !mapping.contains_key(name.trim()) {
                    lines.push(line.trim().to_string());
                }
            }
        }
    }
    let block = format!("## places\n\n{}\n", lines.join("\n"));
    if text.is_empty() {
        return Ok(fs::write(path, block)?);
    }
    let updated = if let Some((s, t)) = places_span(section) {
        format!("{}{}{}", &section[..s], block, &section[t..])
    } else {
        format!("{}\n\n{}", section.trim_end_matches('\n'), block)
    };
    fs::write(path, format!("{}{}{}", &text[..b], updated, &text[e..]))?;
    Ok(())
}

const CENSUS_LUAU: &str = r#"
local out = {}
local roots = { workspace }
for _, root in roots do
	for _, model in root:GetChildren() do
		if model:IsA("Model") or model:IsA("Folder") then
			local parts, castShadow, canQuery, canCollide, anchored, massless, canTouch = 0, 0, 0, 0, 0, 0, 0
			for _, d in model:GetDescendants() do
				if d:IsA("BasePart") then
					parts += 1
					if d.CastShadow then castShadow += 1 end
					if d.CanQuery then canQuery += 1 end
					if d.CanCollide then canCollide += 1 end
					if d.Anchored then anchored += 1 end
					if d.Massless then massless += 1 end
					if d.CanTouch then canTouch += 1 end
				end
			end
			if parts > 0 then
				table.insert(out, model:GetFullName() .. "|" .. parts .. "|" .. castShadow .. "|" .. canQuery .. "|" .. canCollide .. "|" .. anchored .. "|" .. massless .. "|" .. canTouch)
			end
		end
	end
end
print("<<CENSUS " .. #out)
print(table.concat(out, "\n"))
print("CENSUS>>")
"#;
const SCAN_LUAU: &str = r#"
local found = {}
for _, service in game:GetChildren() do
	local ok, descendants = pcall(function()
		return service:GetDescendants()
	end)
	if ok then
		for _, inst in descendants do
			if inst.Name == "AnimSaves" then
				table.insert(found, inst:GetFullName())
			end
		end
	end
end
print("<<RIGS " .. #found)
print(table.concat(found, "\n"))
print("RIGS>>")
"#;
const DELETE_LUAU: &str = r#"
local results = {}
for _, service in game:GetChildren() do
	local ok, descendants = pcall(function()
		return service:GetDescendants()
	end)
	if ok then
		for _, inst in descendants do
			if inst.Name == "AnimSaves" then
				local path = inst:GetFullName()
				local deleted = pcall(function()
					inst:Destroy()
				end)
				table.insert(results, path .. "|" .. (deleted and "done" or "fail"))
			end
		end
	end
end
print("<<RIGS " .. #results)
print(table.concat(results, "\n"))
print("RIGS>>")
"#;
fn opts(args: &[OsString], name: &str, default: &str) -> String {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].to_string_lossy().into_owned())
        .unwrap_or_else(|| default.to_string())
}
fn cache_dir() -> Result<PathBuf> {
    Ok(dirs::home_dir()
        .ok_or_else(|| anyhow!("home directory unavailable"))?
        .join(".cache/harness"))
}
struct PlaceLock(PathBuf, String, fs::File);
impl PlaceLock {
    fn new(pid: u64, session: &str, tool: &str) -> Result<Self> {
        let dir = cache_dir()?;
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("studio-{pid}.lock"));
        let guard = fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(dir.join(format!("studio-{pid}.guard")))?;
        if fs2::FileExt::try_lock_exclusive(&guard).is_err() {
            bail!("studio-busy: another session holds the lock on place {pid} - rerun after it finishes")
        }
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                let process = v["pid"].as_i64().unwrap_or(-1);
                let ts = v["timestamp"].as_f64().unwrap_or(0.0);
                let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
                let alive = process > 0 && unsafe { libc::kill(process as i32, 0) } == 0;
                if alive && now - ts < 3600.0 {
                    bail!(
                        "studio-busy: {} holds the lock on place {pid} - rerun after it finishes",
                        v["session_id"].as_str().unwrap_or("unknown")
                    )
                }
            }
        }
        let token = uuid::Uuid::new_v4().to_string();
        fs::write(
            &path,
            serde_json::to_vec(
                &json!({"session_id":session,"pid":std::process::id(),"tool":tool,"timestamp":SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64(),"owner":token}),
            )?,
        )?;
        Ok(Self(path, token, guard))
    }
}
impl Drop for PlaceLock {
    fn drop(&mut self) {
        if let Ok(bytes) = fs::read(&self.0) {
            if serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v["owner"].as_str().map(str::to_string))
                .as_deref()
                == Some(self.1.as_str())
            {
                let _ = fs::remove_file(&self.0);
            }
        }
        let _ = fs2::FileExt::unlock(&self.2);
    }
}
fn env_result(result: Result<i32>) -> Result<i32> {
    match result {
        Ok(n) => Ok(n),
        Err(e) => {
            let s = e.to_string();
            if let Some((cause, remedy)) = s.split_once(": ") {
                if [
                    "studiomcp",
                    "no-studio",
                    "no-place",
                    "wrong-place",
                    "ambiguous-studio",
                    "unpublished-place",
                    "studio-busy",
                    "scan-",
                    "census-",
                    "universe-",
                ]
                .iter()
                .any(|p| cause.starts_with(p))
                {
                    println!("ENV|{cause}|{remedy}");
                    return Ok(3);
                }
            }
            Err(e)
        }
    }
}
fn clean(args: &[OsString]) -> Result<i32> {
    env_result((|| {
        let root = PathBuf::from(opts(args, "--root", "."));
        let cmd = opts(args, "--mcp-cmd", "");
        let session = opts(args, "--session", "local");
        let delete = args.iter().any(|x| x == "--delete");
        let wanted = read_places_block(&root.join("AGENTS.md"))?
            .values()
            .copied()
            .collect();
        let mut rpc = StudioRpc::new(if cmd.is_empty() { None } else { Some(&cmd) }, 30)?;
        let (_, pid) = rpc.select(&wanted)?;
        if delete {
            rpc.ensure_writable(None)?;
        }
        let _lock = PlaceLock::new(pid, &session, "rig_clean")?;
        let code = if delete { DELETE_LUAU } else { SCAN_LUAU };
        let text = rpc.call("execute_luau", json!({"code":code}), None)?;
        let rows = records(&text, "RIGS", "scan")?;
        if rows.is_empty() {
            return Ok(0);
        }
        let failed = delete && rows.iter().any(|r| r.ends_with("|fail"));
        println!(
            "rig_clean: {}\n",
            if failed {
                "FAILED"
            } else if delete {
                "CLEANED"
            } else {
                "FOUND"
            }
        );
        for row in rows {
            if delete {
                println!("{row}")
            } else {
                println!("{row}|found")
            }
        }
        Ok(if failed { 2 } else { 0 })
    })())
}
const MAP_USAGE: &str = "usage: harness studio map <Name> [--studio-id <id>]";

/// `studio map <Name>`: records the PlaceId of the place open in Studio as `Name` in the
/// AGENTS.md `## places` block. A local file or an unsaved place is refused, as are a name the
/// manifest does not list and a PlaceId another name already holds.
fn map(args: &[OsString]) -> Result<i32> {
    env_result((|| {
        let root = PathBuf::from(opts(args, "--root", "."));
        let cmd = opts(args, "--mcp-cmd", "");
        let studio_id = opts(args, "--studio-id", "");
        let mut names = Vec::new();
        let mut i = 0;
        while i < args.len() {
            let a = args[i].to_string_lossy();
            if ["--root", "--mcp-cmd", "--studio-id"].contains(&a.as_ref()) {
                i += 2;
                continue;
            }
            if a == "--help" || a == "-h" {
                println!("{MAP_USAGE}");
                return Ok(0);
            }
            if a.starts_with('-') {
                println!("{MAP_USAGE}");
                return Ok(2);
            }
            names.push(a.into_owned());
            i += 1;
        }
        let [name] = names.as_slice() else {
            println!("{MAP_USAGE}");
            return Ok(2);
        };
        let valid = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && name.chars().all(|c| c.is_ascii_alphanumeric());
        if !valid {
            println!("map|REFUSED|place names are ASCII letters and digits, starting with a letter");
            return Ok(2);
        }
        let manifest: Option<Value> = fs::read(root.join("manifest.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        if let Some(places) = manifest.as_ref().and_then(|m| m["places"].as_array()) {
            if !places.iter().any(|p| p.as_str() == Some(name.as_str())) {
                let listed: Vec<&str> = places.iter().filter_map(Value::as_str).collect();
                println!(
                    "map|REFUSED|{name} is not a manifest place; places: {}",
                    listed.join(", ")
                );
                return Ok(2);
            }
        }
        let mut rpc = StudioRpc::new(if cmd.is_empty() { None } else { Some(&cmd) }, 30)?;
        let studios = rpc.list_studios()?;
        let entry = if studio_id.is_empty() {
            match studios.as_slice() {
                [] => bail!("no-studio: Open the place in Roblox Studio with MCP enabled, then retry."),
                [one] => one,
                _ => bail!("ambiguous-studio: Several Studios are open; pass --studio-id from list_roblox_studios."),
            }
        } else {
            studios
                .iter()
                .find(|s| s["id"] == studio_id.as_str())
                .ok_or_else(|| anyhow!("no-studio: Studio {studio_id} is not open; pass an id from list_roblox_studios."))?
        };
        let id = entry["id"].as_str().unwrap_or_default().to_string();
        if let Err(e) = crate::studio_link::check_writable(entry) {
            println!("map|REFUSED|{e:#}");
            return Ok(2);
        }
        let identity = rpc.read_place_identity(&id)?;
        let place_id = identity["place_id"].as_u64().unwrap_or(0);
        if place_id == 0 {
            bail!("unpublished-place: Publish the place to Roblox, then retry.")
        }
        let agents = root.join("AGENTS.md");
        let mut mapping = read_places_block(&agents)?;
        if let Some((owner, _)) = mapping
            .iter()
            .find(|(n, p)| **p == place_id && n.as_str() != name)
        {
            println!("map|REFUSED|PlaceId {place_id} is already mapped to {owner}");
            return Ok(2);
        }
        let previous = mapping.insert(name.clone(), place_id);
        write_places_block(&agents, &mapping)?;
        println!(
            "place|{name}|{place_id}|universe={}|{}",
            identity["universe_id"],
            match previous {
                Some(old) if old == place_id => "unchanged".to_string(),
                Some(old) => format!("replaced={old}"),
                None => "added".to_string(),
            }
        );
        Ok(0)
    })())
}

fn census(args: &[OsString]) -> Result<i32> {
    env_result((|| {
        let root = PathBuf::from(opts(args, "--root", "."));
        let cmd = opts(args, "--mcp-cmd", "");
        let session = opts(args, "--session", "local");
        let wanted = read_places_block(&root.join("AGENTS.md"))?
            .values()
            .copied()
            .collect();
        let studio_id = opts(args, "--studio-id", "");
        let mut rpc = StudioRpc::new(if cmd.is_empty() { None } else { Some(&cmd) }, 30)?;
        let pid = if studio_id.is_empty() {
            rpc.select(&wanted)?.1
        } else {
            let identity = rpc.read_place_identity(&studio_id)?;
            rpc.set_target(&studio_id);
            identity["place_id"].as_u64().unwrap_or(0)
        };
        let _lock = PlaceLock::new(pid, &session, "map_census")?;
        let text = rpc.call("execute_luau", json!({"code":CENSUS_LUAU}), None)?;
        let rows = records(&text, "CENSUS", "census")?;
        let mut data = BTreeMap::new();
        for row in rows {
            let p = row.split('|').collect::<Vec<_>>();
            if p.len() == 8 {
                let nums = p[1..]
                    .iter()
                    .map(|n| n.parse::<i64>())
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                data.insert(p[0].to_string(), nums);
            }
        }
        let mut notes = Vec::new();
        for (path, n) in &data {
            let mut opts = Vec::new();
            for (name, i) in [
                ("CastShadow", 1),
                ("CanQuery", 2),
                ("CanCollide", 3),
                ("CanTouch", 6),
            ] {
                if n[i] > 0 {
                    opts.push(format!("{name} on {}/{}", n[i], n[0]))
                }
            }
            if n[0] > n[4] {
                opts.push(format!("unanchored {}/{}", n[0] - n[4], n[0]))
            }
            if !opts.is_empty() {
                notes.push(format!("census|{path}|{} parts|{}", n[0], opts.join(", ")))
            }
        }
        // Scripts to scan: the place's own scripts, read into memory and labelled by
        // instance path.
        let set = rpc.read_sources(
            &crate::source::Scope::Place,
            &mut crate::source::SourceCache::new(),
        )?;
        let sources: Vec<(String, std::sync::Arc<str>)> = set
            .entries
            .into_iter()
            .map(|entry| (entry.instance_path, entry.text))
            .collect();
        let re = Regex::new(r#"([%\w_.\[\]"']+):(Destroy|Clone)\s*\("#).unwrap();
        let mut skipped = Vec::new();
        let mut findings = Vec::new();
        for (label, text) in &sources {
            for (line_no, line) in text.lines().enumerate() {
                for m in re.captures_iter(line) {
                    let chain = &m[1];
                    let method = &m[2];
                    let leaf = chain
                        .rsplit('.')
                        .next()
                        .unwrap()
                        .trim_matches(&['\"', '\'', '[', ']'][..]);
                    let hit = data
                        .iter()
                        .find(|(p, _)| *p == leaf || p.ends_with(&format!(".{leaf}")));
                    if let Some((target, n)) = hit {
                        if n[0] > 1000 {
                            findings.push((
                                label.clone(),
                                line_no + 1,
                                m.get(1).unwrap().start() + 1,
                                format!("{chain}:{method} on {target} ({} parts)", n[0]),
                            ));
                        }
                    } else {
                        skipped.push(format!("{label}:{} {chain}:{method}", line_no + 1));
                    }
                }
            }
        }
        if findings.is_empty() {
            println!("map_census: MEASURED")
        } else {
            println!("map_census: NOTED\n");
            let mut previous = None;
            for (path, line, col, subject) in findings {
                if previous.as_ref() != Some(&path) {
                    if previous.is_some() {
                        println!()
                    }
                    println!("{path}:\n");
                    previous = Some(path);
                }
                println!("{line}|{col}|OPT23|{subject}|frame-stagger - >1000 parts in one frame");
            }
        }
        println!();
        for n in notes.iter().take(30) {
            println!("{n}")
        }
        for s in skipped.iter().take(10) {
            println!("SKIPPED OPT23 {s} - census does not resolve the target")
        }
        Ok(0)
    })())
}

/// Errors the place's language server reports for `place`, outside packages, shared modules
/// and tests, as the boot verdict's `diagnostics` entry.
fn boot_diagnostics(root: &Path, place: &str) -> Result<Value> {
    let args = json!({"place": place, "limit": 500});
    let report = crate::lsp::query(root, "diagnostics", args).map_err(|e| {
        let text = format!("{e:#}");
        match text.split_once(": ") {
            Some((cause, rest)) if !cause.contains(' ') => anyhow!("{cause}: {rest}"),
            _ => anyhow!("lsp-unavailable: {text}"),
        }
    })?;
    let skipped = |path: &str| {
        path.split('/')
            .any(|s| matches!(s, "_Index" | "Packages" | "Modules" | "Tests" | "tests"))
    };
    let errors: Vec<String> = report["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["severity"] == "error")
        .filter(|d| !d["path"].as_str().is_some_and(skipped))
        .map(|d| {
            format!(
                "{}({},{}): {}",
                d["path"].as_str().unwrap_or(""),
                d["line"],
                d["column"],
                d["message"].as_str().unwrap_or("")
            )
        })
        .collect();
    Ok(json!({"pass": errors.is_empty(), "findings": errors.len(),
              "lines": errors.iter().take(20).collect::<Vec<_>>(),
              "plugin": report["plugin"], "truncated": report["truncated"]}))
}

fn boot(args: &[OsString]) -> Result<i32> {
    let root = fs::canonicalize(opts(args, "--root", "."))?;
    let named = opts(args, "--place", "");
    let seconds = opts(args, "--play-seconds", "12.0").parse::<f64>()?;
    let cmd = opts(args, "--mcp-cmd", "");
    let log = opts(args, "--console-log", "");
    let session = opts(args, "--session", "local");
    let mut verdict = json!({"diagnostics":null,"play":null,"pass":false});
    let result = (|| -> Result<i32> {
        let places = read_places_block(&root.join("AGENTS.md")).unwrap_or_default();
        if places.is_empty() {
            bail!("no-places: AGENTS.md under {} maps no place; open one in Studio and map it with `harness studio map <Name>`", root.display())
        }
        let chosen = |pid: Option<u64>| -> Result<String> {
            if !named.is_empty() {
                ensure!(places.contains_key(&named), "unknown-place: {named} is not in AGENTS.md");
                return Ok(named.clone());
            }
            if let Some(pid) = pid {
                if let Some((name, _)) = places.iter().find(|(_, id)| **id == pid) {
                    return Ok(name.clone());
                }
            }
            match places.keys().collect::<Vec<_>>().as_slice() {
                [one] => Ok((*one).clone()),
                _ => bail!("unknown-place: name the place with --place"),
            }
        };
        let (lines, place) = if !log.is_empty() {
            if !Path::new(&log).is_file() {
                bail!("console-log-absent: {log}")
            }
            verdict["diagnostics"] = boot_diagnostics(&root, &chosen(None)?)?;
            (
                fs::read_to_string(log)?
                    .lines()
                    .map(str::to_string)
                    .collect::<Vec<_>>(),
                None,
            )
        } else {
            let wanted = read_places_block(&root.join("AGENTS.md"))?
                .values()
                .copied()
                .collect();
            let mut rpc = StudioRpc::new(if cmd.is_empty() { None } else { Some(&cmd) }, 30)?;
            let (_, pid) = rpc.select(&wanted)?;
            let _lock = PlaceLock::new(pid, &session, "boot_smoke")?;
            verdict["diagnostics"] = boot_diagnostics(&root, &chosen(Some(pid))?)?;
            let before = rpc.call("get_console_output", json!({}), None)?;
            rpc.call("start_stop_play", json!({"is_start":true}), None)?;
            if seconds > 0.0 {
                std::thread::sleep(Duration::from_secs_f64(seconds))
            }
            let after = rpc.call("get_console_output", json!({}), None);
            let stopped = rpc.call("start_stop_play", json!({"is_start":false}), None);
            let after = after?;
            stopped?;
            let base = before.lines().collect::<Vec<_>>();
            let post = after.lines().collect::<Vec<_>>();
            let lines = if post.starts_with(&base) {
                &post[base.len()..]
            } else {
                &post
            };
            (lines.iter().map(|s| s.to_string()).collect(), Some(pid))
        };
        let errors=Regex::new(r"(?i)\berrors?\b|\bexception\b|stack begin|attempt to (index|call|perform|compare)|failed to load|cannot resume|is not a valid member|infinite loop").unwrap();
        let warnings=Regex::new(r"(?i)\bwarn\b|infinite yield|\bfailed\b|services? unavailable|attempted to call require").unwrap();
        let err = lines
            .iter()
            .filter(|s| errors.is_match(s))
            .take(20)
            .collect::<Vec<_>>();
        let warn = lines
            .iter()
            .filter(|s| !errors.is_match(s) && warnings.is_match(s))
            .take(20)
            .collect::<Vec<_>>();
        let mut play = json!({"pass":err.is_empty(),"seconds":if place.is_some(){json!(seconds)}else{Value::Null},"new_lines":lines.len(),"errors":err,"warnings":warn});
        if let Some(pid) = place {
            play["place_id"] = json!(pid)
        }
        verdict["play"] = play;
        let pass = verdict["diagnostics"]["pass"] == true && verdict["play"]["pass"] == true;
        verdict["pass"] = json!(pass);
        Ok(if pass { 0 } else { 2 })
    })();
    let status = match result {
        Ok(s) => s,
        Err(e) => {
            let text = e.to_string();
            if let Some((cause, remedy)) = text.split_once(": ") {
                if [
                    "no-places",
                    "unknown-place",
                    "place-not-connected",
                    "ambiguous-studio",
                    "lsp-",
                    "port-",
                    "console-log-absent",
                    "studiomcp",
                    "no-studio",
                    "wrong-place",
                    "unpublished-place",
                    "ambiguous-studio",
                    "studio-busy",
                ]
                .iter()
                .any(|s| cause.starts_with(s))
                {
                    verdict["environment"] = json!({"cause":cause,"remedy":remedy});
                    println!("{}", verdict);
                    return Ok(3);
                }
            }
            eprintln!("boot_smoke: CRASH {text} - nothing was verified");
            return Ok(2);
        }
    };
    println!("{}", verdict);
    Ok(status)
}

const ARTIFACT_PAGE: usize = 32768;
const ARTIFACT_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Parser)]
struct ArtifactArgs {
    #[arg(long)]
    studio_id: String,
    /// Dot-joined instance path or JSON array of names from the DataModel.
    #[arg(long)]
    driver: String,
    #[arg(long)]
    run: String,
    #[arg(long)]
    out: PathBuf,
    /// Defaults to Edit when stopped and Server during Play.
    #[arg(long)]
    side: Option<String>,
    #[arg(long)]
    mcp_cmd: Option<String>,
}

#[derive(serde::Deserialize)]
struct ArtifactManifest {
    publication: String,
    bytes: usize,
}

fn artifact(args: &[OsString]) -> Result<i32> {
    let mut argv = vec![OsString::from("studio artifact")];
    argv.extend_from_slice(args);
    let a = match ArtifactArgs::try_parse_from(argv) {
        Ok(v) => v,
        Err(e) => {
            e.print()?;
            return Ok(2);
        }
    };
    anyhow::ensure!(
        (1..=96).contains(&a.run.len())
            && a.run
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)),
        "invalid artifact run ID"
    );
    let driver = serde_json::to_string(
        &crate::lsp::paths::container_names(&a.driver).map_err(|e| anyhow!("--driver: {e:#}"))?,
    )?;
    let target = target_code(Some(&driver))?;
    let mut rpc = StudioRpc::new(a.mcp_cmd.as_deref(), 30)?;
    let studios = rpc.list_studios()?;
    let studio = studios
        .iter()
        .find(|s| s["id"] == a.studio_id)
        .ok_or_else(|| anyhow!("studio_id is not in the current Studio list"))?;
    let side = a.side.as_deref().unwrap_or(if studio["mode"] == "Play" {
        "Server"
    } else {
        "Edit"
    });
    let mut lookup = side_guard(side)?;
    lookup.push_str(&target);
    lookup.push_str(&format!(
        "local Artifacts = Target:FindFirstChild(\"Artifacts\")\n\
         assert(Artifacts and Artifacts:IsA(\"Folder\"), \"artifact folder missing\")\n\
         local Run = Artifacts:FindFirstChild({})\n\
         assert(Run and Run:IsA(\"Folder\") and Run:GetAttribute(\"Version\") == 1, \"artifact run missing or unsupported\")\n",
        literal(&a.run)
    ));
    let mut execute = |body: &str| {
        rpc.call(
            "execute_luau",
            json!({"code":format!("{lookup}{body}"),"datamodel_type":side}),
            Some(&a.studio_id),
        )
    };
    let metadata = execute(
        "return game:GetService(\"HttpService\"):JSONEncode({ publication = Run:GetAttribute(\"Publication\"), bytes = Run:GetAttribute(\"Bytes\") })",
    )?;
    let manifest: ArtifactManifest = serde_json::from_str(&metadata)?;
    anyhow::ensure!(
        !manifest.publication.is_empty() && manifest.bytes <= ARTIFACT_LIMIT,
        "invalid artifact metadata"
    );
    let parent = a
        .out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    let pages = manifest.bytes.div_ceil(ARTIFACT_PAGE);
    for index in 1..=pages {
        let page = execute(&format!(
            "assert(Run:GetAttribute(\"Publication\") == {} and Run:GetAttribute(\"Bytes\") == {}, \"artifact changed during collection\")\n\
             local Page = Run:FindFirstChild(\"{index}\")\n\
             assert(Page and Page:IsA(\"StringValue\"), \"artifact page {index} missing\")\n\
             return Page.Value",
            literal(&manifest.publication), manifest.bytes
        ))?;
        let size = (manifest.bytes - (index - 1) * ARTIFACT_PAGE).min(ARTIFACT_PAGE);
        anyhow::ensure!(
            page.len() == size * 2,
            "invalid artifact page {index} length"
        );
        temp.write_all(&hex::decode(page)?)?;
    }
    temp.persist(&a.out)?;
    println!("artifact|{} bytes|{}", manifest.bytes, a.out.display());
    Ok(0)
}

#[derive(Parser)]
struct OutputArgs {
    #[arg(long, conflicts_with = "input")]
    studio_id: Option<String>,
    #[arg(long, conflicts_with_all = ["side", "script", "run"])]
    input: Option<PathBuf>,
    #[arg(long)]
    scope: Option<String>,
    #[arg(long)]
    since: Option<PathBuf>,
    #[arg(long)]
    contains: Vec<String>,
    #[arg(long, default_value_t = 40)]
    tail: usize,
    #[arg(long, default_value_t = 8000)]
    max_chars: usize,
    #[arg(long)]
    mcp_cmd: Option<String>,
    #[arg(long)]
    side: Option<String>,
    #[arg(long)]
    script: Option<String>,
    #[arg(long)]
    run: Option<String>,
    #[arg(long, default_value_t = 0.0)]
    wait: f64,
}
fn canonical_json(v: &Value) -> String {
    match v {
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical_json).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(o) => {
            let mut keys = o.keys().collect::<Vec<_>>();
            keys.sort();
            format!(
                "{{{}}}",
                keys.iter()
                    .map(|k| format!(
                        "{}: {}",
                        serde_json::to_string(k).unwrap(),
                        canonical_json(&o[*k])
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        _ => serde_json::to_string(v).unwrap(),
    }
}
fn unique_push(v: &mut Vec<String>, value: String) {
    if !v.contains(&value) {
        v.push(value)
    }
}
/// Prints how the decoded run's recorded digests compare with the scripts in Studio `id` and
/// returns false when they are stale or cannot be read. Disk is never consulted.
fn studio_output_freshness(
    mcp_cmd: Option<&str>,
    id: &str,
    records: &[crate::buffer::Record],
) -> bool {
    let recorded: Vec<(String, String)> = records
        .iter()
        .flat_map(|r| r.result.sources.iter())
        .map(|s| (s.instance.clone(), s.digest.clone()))
        .collect();
    let report = if recorded.is_empty() {
        Ok(crate::source_digest::unrecorded("studio"))
    } else {
        crate::studio_write::StudioTarget {
            studio_id: id.to_string(),
            mcp_cmd: mcp_cmd.map(str::to_string),
        }
        .connect()
        .and_then(|mut rpc| crate::source_digest::studio_freshness(&mut rpc, &recorded))
    };
    let report = match report {
        Ok(report) => report,
        Err(e) => {
            println!("FRESHNESS|unavailable|source=studio|{e:#}");
            return false;
        }
    };
    println!(
        "FRESHNESS|{}|source=studio|checked={}",
        report["status"].as_str().unwrap_or(""),
        report["checked"]
    );
    for entry in report["stale"].as_array().into_iter().flatten() {
        let current: Vec<&str> = entry["studio"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e["digest"].as_str())
            .collect();
        println!(
            "STALE|{}|recorded={}|studio={}",
            entry["instance"].as_str().unwrap_or(""),
            entry["recorded"].as_str().unwrap_or(""),
            current.join(",")
        );
    }
    for instance in report["unresolved"].as_array().into_iter().flatten() {
        println!("UNRESOLVED|{}", instance.as_str().unwrap_or(""));
    }
    report["status"] != "stale"
}

fn output(args: &[OsString]) -> Result<i32> {
    let mut argv = vec![OsString::from("studio output")];
    argv.extend_from_slice(args);
    let a = match OutputArgs::try_parse_from(argv) {
        Ok(v) => v,
        Err(e) => {
            e.print()?;
            return Ok(2);
        }
    };
    let result = (|| -> Result<i32> {
        if a.input.is_none() && a.studio_id.is_none() {
            bail!("one of --studio-id or --input is required")
        }
        if !(1..=1000).contains(&a.tail) || !(1..=100000).contains(&a.max_chars) {
            bail!("tail must be 1..1000; max-chars must be 1..100000")
        }
        if !(0.0..=300.0).contains(&a.wait) {
            bail!("wait must be 0..300")
        }
        let fields = [a.side.as_ref(), a.script.as_ref(), a.run.as_ref()];
        let decode = fields.iter().any(|x| x.is_some());
        if decode && fields.iter().any(|x| x.is_none()) {
            bail!("side, script and run required together")
        }
        if let Some(side) = &a.side {
            if side != "SERVER" && side != "CLIENT" {
                bail!("invalid side")
            }
        }
        let expected = if decode {
            Some((
                a.side.clone().unwrap(),
                a.script.clone().unwrap(),
                a.run.clone().unwrap(),
            ))
        } else {
            None
        };
        let scope = if let Some(p) = &a.input {
            format!(
                "file:{}",
                a.scope
                    .clone()
                    .unwrap_or(fs::canonicalize(p)?.to_string_lossy().into_owned())
            )
        } else {
            format!("studio:{}", a.studio_id.as_ref().unwrap())
        };
        let deadline = Instant::now() + Duration::from_secs_f64(a.wait);
        let mut since = a.since.clone();
        let mut retained = Vec::new();
        let mut shown = BTreeSet::new();
        loop {
            let console = if let Some(p) = &a.input {
                fs::read_to_string(p)?
            } else {
                let id = a.studio_id.as_deref().unwrap();
                let mut rpc = StudioRpc::new(a.mcp_cmd.as_deref(), 30)?;
                if !rpc.list_studios()?.iter().any(|v| v["id"] == id) {
                    bail!("studio_id is not in the current Studio list")
                }
                rpc.call("get_console_output", json!({"studio_id":id}), Some(id))?
            };
            let mut before = String::new();
            let mut transport = Vec::<String>::new();
            let mut errors = Vec::<String>::new();
            if let Some(path) = &since {
                use sha2::{Digest, Sha256};
                let bytes = fs::read(path)?;
                let hash = hex::encode(Sha256::digest(&bytes));
                if path.file_stem().and_then(|s| s.to_str()) != Some(&hash) {
                    bail!("snapshot hash mismatch")
                }
                let v: Value = serde_json::from_slice(&bytes)?;
                if v["schema"] != "harness-console-v1" || v["scope"] != scope {
                    bail!("snapshot scope mismatch")
                }
                before = v["console"].as_str().unwrap_or("").to_string();
                transport = v["transport"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                errors = v["errors"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
            }
            let old = before.lines().collect::<Vec<_>>();
            let new = console.lines().collect::<Vec<_>>();
            let (lines, continuity) = if old.is_empty() {
                (&new[..], "baseline")
            } else if new.starts_with(&old) {
                (&new[old.len()..], "append")
            } else {
                (&new[..], "reset-or-rotation")
            };
            let selected = lines
                .iter()
                .filter(|line| a.contains.iter().all(|t| line.contains(t)))
                .copied()
                .collect::<Vec<_>>();
            let displayed = &selected[selected.len().saturating_sub(a.tail)..];
            let text = displayed.join("\n");
            let error_re = Regex::new(r"(?i)error|exception|stack begin|stack end|FAIL\|").unwrap();
            let mut controls = Vec::new();
            for line in lines {
                if let Some(record) = crate::buffer::transport_record(line) {
                    unique_push(&mut transport, record.to_string());
                } else if error_re.is_match(line) {
                    unique_push(&mut errors, (*line).to_string())
                }
                if line.contains("|CTRL|") {
                    controls.push((*line).to_string())
                }
            }
            if transport.len() > 8192 {
                bail!("transport retention limit; collect each run separately")
            }
            let payload = json!({"schema":"harness-console-v1","scope":scope,"console":console,"transport":transport,"errors":errors});
            let raw = format!("{}\n", canonical_json(&payload));
            use sha2::{Digest, Sha256};
            let cache = cache_dir()?.join("console");
            fs::create_dir_all(&cache)?;
            let artifact = cache.join(format!(
                "{}.json",
                hex::encode(Sha256::digest(raw.as_bytes()))
            ));
            let mut temp = tempfile::NamedTempFile::new_in(&cache)?;
            temp.write_all(raw.as_bytes())?;
            temp.persist(&artifact)?;
            since = Some(artifact.clone());
            for err in &errors {
                unique_push(&mut retained, err.clone())
            }
            for notice in controls {
                if shown.insert(notice.clone()) {
                    println!("{notice}")
                }
            }
            let shortened = text
                .chars()
                .rev()
                .take(a.max_chars)
                .collect::<String>()
                .chars()
                .rev()
                .collect::<String>();
            if !decode {
                if a.studio_id.is_some() && !transport.is_empty() {
                    let mut c = crate::buffer::Collector::new(None);
                    c.feed(&transport.join("\n"));
                    println!("{}", crate::buffer::summary(&c.finish()?));
                } else {
                    println!(
                        "{}",
                        shortened
                            .lines()
                            .filter(|line| !line.contains("|CTRL|") && !line.contains("|BUF|"))
                            .collect::<Vec<_>>()
                            .join("\n")
                    );
                }
                for error in &errors {
                    if !shortened.contains(error) {
                        println!("{error}")
                    }
                }
                println!("OUTPUT|{continuity}|artifact={}", artifact.display());
                return Ok(0);
            }
            let mut collector = crate::buffer::Collector::new(expected.clone());
            collector.feed(&transport.join("\n"));
            match collector.finish() {
                Ok(records) => {
                    println!("{}", crate::buffer::summary(&records));
                    for err in &retained {
                        println!("{err}")
                    }
                    let fresh = studio_output_freshness(
                        a.mcp_cmd.as_deref(),
                        a.studio_id.as_deref().unwrap(),
                        &records,
                    );
                    let passed = records.iter().all(|r| r.result.status == "pass");
                    println!("OUTPUT|artifact={}", artifact.display());
                    return Ok(if fresh && passed { 0 } else { 2 });
                }
                Err(e) => {
                    let msg = e.to_string();
                    if (msg == "missing output" || msg == "incomplete buffer")
                        && Instant::now() < deadline
                    {
                        std::thread::sleep(
                            Duration::from_millis(250)
                                .min(deadline.saturating_duration_since(Instant::now())),
                        );
                        continue;
                    }
                    for err in &retained {
                        println!("{err}")
                    }
                    println!("OUTPUT|artifact={}", artifact.display());
                    if msg == "missing output" {
                        let side = a.side.as_deref().unwrap_or("");
                        return Err(anyhow!("{msg}{}", crate::buffer::missing_hint(side)));
                    }
                    return Err(e);
                }
            }
        }
    })();
    match result {
        Ok(v) => Ok(v),
        Err(e) => {
            println!("OUTPUT|rejected|{e}");
            Ok(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(find: &str, replace: &str) -> Pair {
        Pair {
            find: find.into(),
            replace: replace.into(),
        }
    }

    #[test]
    fn pairs_apply_in_order_and_refuse_zero_several_or_overlapping_matches() {
        let text = "return 10 -- 炎\n";
        let out = apply_pairs(text, &[pair("10", "25"), pair("25 --", "30 --")]).unwrap();
        assert_eq!(out, "return 30 -- 炎\n");
        assert!(apply_pairs(text, &[pair("99", "x")])
            .unwrap_err()
            .to_string()
            .contains("zero times"));
        assert!(apply_pairs("a a", &[pair("a", "b")])
            .unwrap_err()
            .to_string()
            .contains("several times"));
        assert!(apply_pairs("aaa", &[pair("aa", "b")]).is_err());
        assert!(apply_pairs("炎炎", &[pair("炎", "x")]).is_err());
    }
}
