mod boilerplate;
pub(crate) use boilerplate::{write_boilerplate_studio, BoilerplateKind};

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const SCAFFOLD: &str = "scaffold";
const BOILER: &str = "boiler";
const MODULE_HELP: &str = r#"Usage:
  harness [--root PROJECT] scaffold module --test <Mode>.<Name> --place <Place> --studio-id <id> [--side server|client]

--test creates a disabled test driver in that Studio under ServerScriptService.Tests or
StarterPlayer.StarterPlayerScripts.Tests in one batch commit, and pushes TestSupport beside it
when absent. Modes are Fix, Diagnose, Measure and LIVE. LIVE creates a server and client pair
of the same name, one under each Tests folder, that pass `check studio`; omit --side. Each
created script's digest is printed for `studio source persist`. The Studio's PlaceId must
match the AGENTS.md `## places` entry for --place."#;
const SERVER_ENTRY: &str = r#"const ServerScriptService = game:GetService("ServerScriptService")
const ReplicatedStorage = game:GetService("ReplicatedStorage")
const Players = game:GetService("Players")

const packages = ReplicatedStorage:FindFirstChild("Packages")
const cleanupModule = packages and packages:FindFirstChild("EntityCleanup")
if cleanupModule then
	const EntityCleanup = require(cleanupModule)
	Players.PlayerRemoving:Connect(function(player)
		EntityCleanup:Cleanup(player)
	end)
end

local roots = { ServerScriptService.Services }
local placeServices = ServerScriptService:FindFirstChild("PlaceServices")
if placeServices then
	table.insert(roots, placeServices)
end

for _, root in roots do
	for _, child in root:GetChildren() do
		if child:IsA("ModuleScript") then
			local service = require(child)
			if type(service) == "table" and type(service.Start) == "function" then
				task.spawn(function()
					service:Start()
				end)
			end
		end
	end
end
"#;
const CLIENT_ENTRY: &str = r#"local Players = game:GetService("Players")

local playerScripts = Players.LocalPlayer:WaitForChild("PlayerScripts")
local roots = { playerScripts.Controllers }
local placeControllers = playerScripts:FindFirstChild("PlaceControllers")
if placeControllers then
	table.insert(roots, placeControllers)
end

for _, root in roots do
	for _, child in root:GetChildren() do
		if child:IsA("ModuleScript") then
			local controller = require(child)
			if type(controller) == "table" and type(controller.Start) == "function" then
				task.spawn(function()
					controller:Start()
				end)
			end
		end
	end
end
"#;
const GUI_FRAME: &str = r#"const Players = game:GetService("Players")

const Player = Players.LocalPlayer

const m = {}

-- privates

-- publics
function m:Start()
	local gui = Player:WaitForChild("PlayerGui", 10)
	if not gui then
		warn(script.Name .. " | no PlayerGui after 10s | the GUI does not start")
		return
	end
end

return m
"#;
const TOOL_FRAME:&str = "const m = {}\n\n-- privates\n\n-- publics\nfunction m:Start()\nend\n\nfunction m:Equipped(player, tool)\nend\n\nfunction m:Activated(player, tool)\nend\n\n-- events\n\nreturn m\n";
const UPDATE_FRAME:&str = "const RELEASE_DATE = \"{date}\"\n\nconst m = {{\n\tReleaseDate = \"{date}\"\n}}\n\n-- privates\n\n-- publics\nfunction m:Start()\n\tif m.notLatestUpdate then\n\t\treturn\n\tend\nend\n\nfunction m:Destroy()\nend\n\n-- events\n\nreturn m\n";
const DATA_FRAME: &str = "export type Entry = {\n\tName: string,\n}\n\nreturn {}\n";
const TEST_FRAME: &str = r#"-- {what}
-- {how}
local ENABLED = false
local RunService = game:GetService("RunService")

if not ENABLED or not RunService:IsStudio() then
    return
end

local Runner = require(script.Parent.TestSupport.Runner)
Runner.RunAsync(script, {{
    id = "{id}", -- One question; new question needs a new ID.
    timeout = 30,
    setup = function(context)
        -- Own fixtures through context. Declare metrics and spike thresholds here.
    end,
    warmup = function(context)
        -- Warm the representative workload outside measurement.
    end,
    workload = function(context)
        -- Stop on the declared acceptance condition. Missing assertions cannot pass.
        context:check(false, "test question and stopping condition required")
    end,
}})
"#;
const LIVE_FRAME: &str = r#"-- {spec} {half} half: state one question and its stopping condition.
-- Set RunId on both halves in stopped Edit, enable the pair, then playtest.
const RUN_ID_ATTRIBUTE = "RunId"

const RunService = game:GetService("RunService")

const Runner = require(script.Parent.TestSupport.Runner)

if not RunService:IsStudio() or not script:GetAttribute(RUN_ID_ATTRIBUTE) then
	return
end

Runner.RunAsync(script, {
	id = "{spec}.{Half}",
	timeout = 60,
	workload = function(context)
		-- Drive the scenario and stop on the acceptance condition.
		context:check(false, "test question and stopping condition required")
	end,
})
"#;
const FIELDS: &[&str] = &[
    "gameplay",
    "places",
    "services",
    "controllers",
    "assets",
    "harness",
];
const IGNORE: &str = "# BEGIN rblx-new-game\n/.agents/\n/.claude/\n/.codex/\n/.serena/\n/.roblox\n.DS_Store\n# END rblx-new-game";
const URL: &str = "https://github.com/lennyRBLX/rblx-harness.git";
fn frame(src: &str, name: &str) -> String {
    match (src,name) {
    (SCAFFOLD,"SERVER_ENTRY")=>SERVER_ENTRY.into(),
    (SCAFFOLD,"CLIENT_ENTRY")=>CLIENT_ENTRY.into(),
    (SCAFFOLD,"SERVICE_FRAME")=>"local m = {}\n\n-- privates\n\n-- publics\nfunction m:Start()\nend\n\n-- events\n\nreturn m\n".into(),
    (SCAFFOLD,"CONTROLLER_FRAME")=>"local m = {}\n\n-- privates\n\n-- publics\nfunction m:Start()\nend\n\nreturn m\n".into(),
    (BOILER,"FRAME")=>"const m = {}\n\n-- privates\n\n-- publics\nfunction m:Start()\nend\n\n-- events\n\nreturn m\n".into(),
    (BOILER,"CONTROLLER_FRAME")=>"const m = {}\n\n-- privates\n\n-- publics\nfunction m:Start()\nend\n\nreturn m\n".into(),
    (BOILER,"GUI_FRAME")=>GUI_FRAME.into(),
    (BOILER,"TOOL_FRAME")=>TOOL_FRAME.into(),
    (BOILER,"UPDATE_FRAME")=>UPDATE_FRAME.into(),
    (BOILER,"DATA_FRAME")=>DATA_FRAME.into(),
    (BOILER,"TEST_FRAME")=>TEST_FRAME.into(),
    _=>unreachable!()
}
}
/// A scaffold template compiled into the binary: `SERVER_ENTRY`, `CLIENT_ENTRY`,
/// `SERVICE_FRAME` or `CONTROLLER_FRAME`.
pub fn template(name: &str) -> String {
    frame(SCAFFOLD, name)
}
/// The interview's place list, validated.
pub(crate) fn parse_places(text: &str) -> Result<Vec<String>> {
    places(text)
}
/// `shared: Name; Place: Name` scopes and names, validated against `places`.
pub(crate) fn parse_components(text: &str, places: &[String]) -> Result<Vec<(String, String)>> {
    components(text, places)
}
fn safe(s: &str) -> bool {
    let mut b = s.bytes();
    b.next().map_or(false, |c| c.is_ascii_alphabetic()) && b.all(|c| c.is_ascii_alphanumeric())
}
fn root() -> Result<PathBuf> {
    Ok(std::env::current_dir()?)
}
fn put(p: &Path, s: &str, overwrite: bool) -> Result<()> {
    if !overwrite && p.exists() {
        return Ok(());
    }
    fs::create_dir_all(p.parent().unwrap())?;
    fs::write(p, s)?;
    Ok(())
}
fn json_put(p: &Path, v: &Value) -> Result<()> {
    put(p, &format!("{}\n", serde_json::to_string_pretty(v)?), true)
}
fn canonical(p: &Path) -> Result<PathBuf> {
    fs::canonicalize(p).map_err(|_| anyhow!("project root is absent"))
}
fn ignore(root: &Path) -> Result<()> {
    let p = root.join(".gitignore");
    let current = fs::read_to_string(&p).unwrap_or_default();
    let re = regex::Regex::new(r"(?s)# BEGIN rblx-new-game.*?# END rblx-new-game\s*")?;
    let retained = re.replace_all(&current, "");
    let retained = retained.trim();
    put(
        &p,
        &format!(
            "{}{}{}\n",
            retained,
            if retained.is_empty() { "" } else { "\n\n" },
            IGNORE
        ),
        true,
    )
}
fn load(root: &Path) -> Value {
    let mut v: Value = fs::read(root.join("manifest.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(Value::is_object)
        .unwrap_or(json!({}));
    for k in ["places", "assets"] {
        if let Some(a) = v[k].as_array() {
            let s = a
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            v[k] = json!(if s.is_empty() && k == "assets" {
                "none".to_string()
            } else {
                s
            });
        }
    }
    if let Some(b) = v["harness"].as_bool() {
        v["harness"] = json!(if b { "yes" } else { "no" });
    }
    v
}
fn places(s: &str) -> Result<Vec<String>> {
    let v: Vec<String> = s
        .split([',', ';', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if v.is_empty() || v.iter().any(|x| !safe(x)) {
        bail!("places must be comma-separated safe names")
    }
    let set: BTreeSet<_> = v.iter().map(|x| x.to_lowercase()).collect();
    if set.len() != v.len() {
        bail!("each place must be named once")
    }
    Ok(v)
}
fn components(s: &str, places: &[String]) -> Result<Vec<(String, String)>> {
    if s.trim().eq_ignore_ascii_case("none") {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for clause in s
        .split([';', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (scope, raw) = clause
            .split_once(':')
            .ok_or_else(|| anyhow!("use 'shared: Name; Place: Name' or none"))?;
        let scope = scope.trim();
        let scope = if scope.eq_ignore_ascii_case("shared") {
            "shared".to_string()
        } else if !places.is_empty() {
            places
                .iter()
                .find(|p| p.eq_ignore_ascii_case(scope))
                .cloned()
                .ok_or_else(|| anyhow!("unknown place scope: {}", scope))?
        } else if safe(scope) {
            scope.to_string()
        } else {
            bail!("invalid scope: {}", scope)
        };
        let names: Vec<_> = raw
            .split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .collect();
        if names.is_empty() {
            bail!("{} must name at least one module", scope)
        }
        for name in names {
            if !safe(name) {
                bail!("invalid module name: {}", name)
            }
            for suffix in ["service", "controller"] {
                if name.to_lowercase().ends_with(suffix) {
                    let bare = &name[..name.len() - suffix.len()];
                    if bare.is_empty() {
                        bail!(
                            "module names must omit Service and Controller suffixes: {}",
                            name
                        )
                    }
                    bail!("module names must omit Service and Controller suffixes: use {} instead of {}",bare,name)
                }
            }
            if !seen.insert((scope.to_lowercase(), name.to_lowercase())) {
                bail!("module is repeated: {}:{}", scope, name)
            }
            out.push((scope.clone(), name.to_string()));
        }
    }
    Ok(out)
}
fn assets(s: &str) -> Result<Vec<String>> {
    let normalized = s
        .to_lowercase()
        .replace([',', ';'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if ["all", "accept all", "yes all", "yes to all"].contains(&normalized.as_str()) {
        return Ok(["packages", "services", "controllers"]
            .iter()
            .map(|s| s.to_string())
            .collect());
    }
    if ["none", "no"].contains(&normalized.as_str()) {
        return Ok(vec![]);
    }
    let mut v = Vec::new();
    for t in normalized.split_whitespace() {
        let a = match t {
            "package" | "packages" => "packages",
            "service" | "services" => "services",
            "controller" | "controllers" => "controllers",
            "support" | "and" => continue,
            _ => bail!("unknown asset choice: {}", t),
        };
        if !v.iter().any(|x| x == a) {
            v.push(a.to_string())
        }
    }
    Ok(v)
}
fn yes(s: &str) -> Result<bool> {
    match s.trim().to_lowercase().as_str() {
        "yes" | "y" | "true" | "use" | "accept" => Ok(true),
        "no" | "n" | "false" | "decline" => Ok(false),
        _ => bail!("harness answer must be Yes or No"),
    }
}
fn clean_name(s: &str) -> &str {
    for suffix in [".luau", ".lua"] {
        if let Some(n) = s.strip_suffix(suffix) {
            return n;
        }
    }
    s
}
/// Manifest place names, from a list or the interview's comma-separated answer.
fn manifest_places(manifest: &Value) -> Vec<String> {
    match &manifest["places"] {
        Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        Value::String(text) => places(text).unwrap_or_default(),
        _ => Vec::new(),
    }
}
/// The project as the manifest and the AGENTS.md places block describe it. Services and
/// controllers are the manifest's choices with the instance path organize gives each; scripts
/// themselves live in Studio, and `project_inspect` with a place reads them there.
pub(crate) fn inspect(root: &Path) -> Result<Value> {
    let root = canonical(root)?;
    let manifest: Value = fs::read(root.join("manifest.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(Value::is_object)
        .unwrap_or(json!({}));
    let declared = manifest_places(&manifest);
    let mut ps: BTreeSet<String> = declared.iter().cloned().collect();
    if let Ok(mapped) = crate::studio::read_places_block(&root.join("AGENTS.md")) {
        ps.extend(mapped.into_keys());
    }
    let mut found: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for (cat, shared, local) in [
        (
            "services",
            crate::studio_write::SERVICES,
            crate::studio_write::PLACE_SERVICES,
        ),
        (
            "controllers",
            crate::studio_write::CONTROLLERS,
            crate::studio_write::PLACE_CONTROLLERS,
        ),
    ] {
        let text = manifest[cat].as_str().unwrap_or("none");
        for (scope, name) in components(text, &declared).unwrap_or_default() {
            let parent = if scope == "shared" { shared } else { local };
            let path = crate::studio_write::child(parent, &name);
            found.entry(cat).or_default().push(
                json!({"name":name,"scope":scope,"path":path,"kind":"manifest","category":cat}),
            );
        }
    }
    let mut harness = json!({});
    for (cat, dir) in [
        ("services", "packages/ServerScriptService/Services"),
        (
            "controllers",
            "packages/StarterPlayer/StarterPlayerScripts/Controllers",
        ),
    ] {
        let mut names = BTreeSet::new();
        if let Ok(es) = fs::read_dir(crate::gates::harness_root().join(dir)) {
            for e in es.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                let name = if e.path().is_dir() {
                    n.clone()
                } else if n.ends_with(".lua") || n.ends_with(".luau") {
                    clean_name(&n).to_string()
                } else {
                    continue;
                };
                if safe(&name) {
                    names.insert(name);
                }
            }
        }
        let mut names: Vec<_> = names.into_iter().collect();
        names.sort_by_key(|s| s.to_lowercase());
        harness[cat] = json!(names);
    }
    let mut p: Vec<_> = ps.into_iter().collect();
    p.sort_by_key(|s| s.to_lowercase());
    let existing = root.join("manifest.json").is_file() || !p.is_empty();
    Ok(json!({
        "root": root,
        "project": if existing { "existing" } else { "new" },
        "git": root.join(".git").exists(),
        "harness": root.join("rblx-harness").exists(),
        "places": p,
        "services": found.remove("services").unwrap_or_default(),
        "controllers": found.remove("controllers").unwrap_or_default(),
        "harness_assets": harness,
    }))
}
fn project(root: &Path, args: &[String]) -> Result<i32> {
    let cmd = args.first().map(String::as_str).unwrap_or("");
    match cmd {
        "status" => {
            let state = load(root);
            let missing: Vec<_> = FIELDS
                .iter()
                .filter(|k| state[**k].is_null() || state[**k] == "" || state[**k] == false)
                .copied()
                .collect();
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({"answers":state,"missing":missing}))?
            );
            Ok(if missing.is_empty() { 0 } else { 2 })
        }
        "answer" => {
            let root = canonical(root)?;
            let field = args
                .get(1)
                .ok_or_else(|| anyhow!("answer requires <field> <text>"))?;
            if args.len() < 3 {
                bail!("answer requires <field> <text>")
            }
            if !FIELDS.contains(&field.as_str()) {
                bail!("field must be one of: {}", FIELDS.join(", "))
            }
            let text = args[2..].join(" ").trim().to_string();
            if text.is_empty() {
                bail!("{} answer is empty", field)
            }
            let mut state = load(&root);
            let normalized = match field.as_str() {
                "places" => places(&text)?.join(", "),
                "services" | "controllers" => {
                    let ps = state["places"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(places)
                        .transpose()?
                        .unwrap_or_default();
                    components(&text, &ps)?;
                    text
                }
                "assets" => {
                    let a = assets(&text)?;
                    if a.is_empty() {
                        "none".into()
                    } else {
                        a.join(", ")
                    }
                }
                "harness" => {
                    if yes(&text)? {
                        "yes".into()
                    } else {
                        "no".into()
                    }
                }
                _ => text,
            };
            state[field] = json!(normalized);
            ignore(&root)?;
            json_put(&root.join("manifest.json"), &state)?;
            println!("ANSWERED|{}|{}", field, normalized);
            Ok(0)
        }
        "emit" => match &args[1..] {
            [] => emit(root),
            _ => bail!("usage: scaffold project emit"),
        },
        _ => bail!("unknown project command: {}", cmd),
    }
}

fn sorted(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut entries: Vec<_> = m.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(sorted).collect()),
        x => x,
    }
}
/// `emit`: writes `manifest.json` and `.gitignore`, then project setup writes the guidance
/// files. No script, place or test is written; `harness studio organize` builds each place in
/// Studio.
fn emit(root: &Path) -> Result<i32> {
    let root = canonical(root)?;
    let state = load(&root);
    let missing: Vec<_> = FIELDS
        .iter()
        .filter(|k| state[**k].as_str().map_or(true, |s| s.trim().is_empty()))
        .copied()
        .collect();
    if !missing.is_empty() {
        bail!("missing interview answers: {}", missing.join(", "))
    }
    let ps = places(state["places"].as_str().unwrap())?;
    components(state["services"].as_str().unwrap(), &ps)?;
    components(state["controllers"].as_str().unwrap(), &ps)?;
    let a = assets(state["assets"].as_str().unwrap())?;
    let harness = yes(state["harness"].as_str().unwrap())?;
    if !harness && !a.is_empty() {
        bail!("harness packages, services, and controllers require rblx-harness")
    }
    if harness && !root.join("rblx-harness/Cargo.toml").is_file() {
        bail!("rblx-harness submodule is absent; run harness dependency setup --yes")
    }
    ignore(&root)?;
    // Emit rebuilds the interview fields and keeps every other top-level field, such as
    // `out_of_scope` or recorded `packages`.
    let mut manifest = json!({"schema":1,"gameplay":state["gameplay"],"places":ps,"services":state["services"],"controllers":state["controllers"],"assets":a,"harness":harness});
    if let Value::Object(fields) = &state {
        for (key, value) in fields {
            if manifest.get(key).is_none() {
                manifest[key] = value.clone();
            }
        }
    }
    let manifest = sorted(manifest);
    json_put(&root.join("manifest.json"), &manifest)?;
    if harness {
        let args = [
            OsString::from("--project"),
            root.as_os_str().to_owned(),
            OsString::from("--from-state"),
        ];
        if !matches!(crate::setup::run(&args), Ok(0)) {
            bail!("project integration failed; keep manifest.json; do not rerun scaffold; retry integration with: harness setup --project {} --from-state",root.display())
        }
    } else {
        put(&root.join("AGENTS.md"),&format!("# Project\n\nGameplay loop: {}\n\nServices: {}\n\nControllers: {}\n\n## places\n\n{}\n\n## Assets\n\nnone\n",state["gameplay"].as_str().unwrap(),state["services"].as_str().unwrap(),state["controllers"].as_str().unwrap(),ps.iter().map(|p|format!("- {}",p)).collect::<Vec<_>>().join("\n")),false)?
    }
    let project = root.file_name().unwrap_or_default().to_string_lossy();
    println!(
        "EMITTED|{}|places={}|assets={}",
        project,
        ps.join(","),
        if a.is_empty() { "none".into() } else { a.join(",") }
    );
    for p in &ps {
        println!("NEXT|open {p} in Studio and run: harness studio map {p}; then: harness studio organize --place {p}");
    }
    Ok(0)
}

fn git(root: &Path, args: &[&str], check: bool) -> Result<std::process::Output> {
    let o = Command::new("git").args(args).current_dir(root).output()?;
    if check && !o.status.success() {
        let s = if o.stderr.is_empty() {
            &o.stdout
        } else {
            &o.stderr
        };
        let s = String::from_utf8_lossy(s);
        bail!("{}", s.trim().chars().take(500).collect::<String>())
    }
    Ok(o)
}
fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    let o = git(root, args, false)?;
    Ok(if o.status.success() {
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    } else {
        String::new()
    })
}
fn configured(root: &Path, key: &str) -> Result<String> {
    git_text(root, &["config", "-f", ".gitmodules", "--get", key])
}
fn indexed(root: &Path) -> Result<bool> {
    Ok(
        git_text(root, &["ls-files", "--stage", "--", "rblx-harness"])?
            .lines()
            .any(|l| l.starts_with("160000 ") && l.ends_with("\trblx-harness")),
    )
}
fn registered(root: &Path) -> Result<bool> {
    Ok(
        configured(root, "submodule.rblx-harness.path")? == "rblx-harness"
            && configured(root, "submodule.rblx-harness.url")? == URL
            && indexed(root)?
            && git_text(root, &["ls-files", "--stage", "--", ".gitmodules"])?
                .lines()
                .any(|l| l.starts_with("100644 "))
            && git(root, &["diff", "--quiet", "--", ".gitmodules"], false)?
                .status
                .success(),
    )
}
fn valid(p: &Path) -> bool {
    [
        "Cargo.toml",
        "shared/CORE.md",
        "shared/skills/rblx-new-game/SKILL.md",
    ]
    .iter()
    .all(|x| p.join(x).is_file())
}
fn symlink(p: &Path) -> bool {
    fs::symlink_metadata(p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}
fn exists(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok()
}
fn update(root: &Path) -> Result<()> {
    git(root, &["submodule", "sync", "--", "rblx-harness"], true)?;
    git(
        root,
        &[
            "submodule",
            "update",
            "--init",
            "--recursive",
            "--",
            "rblx-harness",
        ],
        true,
    )?;
    Ok(())
}
fn dependency(root: &Path, args: &[String]) -> Result<i32> {
    let command = args.first().map(String::as_str).unwrap_or("");
    let dest = root.join("rblx-harness");
    match command {
        "status" => {
            if registered(root)? && !symlink(&dest) && valid(&dest) {
                println!("dependency-status|READY|submodule");
                return Ok(0);
            }
            if !configured(root, "submodule.rblx-harness.path")?.is_empty()
                || !configured(root, "submodule.rblx-harness.url")?.is_empty()
                || indexed(root)?
                || exists(&dest)
                || exists(&root.join(".rblx-harness"))
            {
                println!("dependency-status|INVALID|submodule")
            } else {
                println!("dependency-status|ABSENT")
            }
            Ok(2)
        }
        "init" => {
            if !registered(root)? {
                bail!("rblx-harness is not registered as the required Git submodule")
            }
            if symlink(&dest) {
                bail!("rblx-harness submodule path must not be a symlink")
            }
            update(root)?;
            if !valid(&dest) {
                bail!("initialized submodule is invalid")
            }
            println!("dependency-init|READY|submodule");
            Ok(0)
        }
        "setup" => {
            if !args.iter().any(|x| x == "--yes") {
                println!("CONSENT_REQUIRED|rblx-harness adds Codex and Claude Code skills, four agents,rules, tools, templates, and selected shared assets.");
                return Ok(3);
            }
            if !root.is_dir() {
                bail!("project directory is absent: {}", root.display())
            }
            let top = git_text(root, &["rev-parse", "--show-toplevel"])?;
            if fs::canonicalize(top).ok() != fs::canonicalize(root).ok() {
                git(root, &["init"], true)?;
            }
            ignore(root)?;
            let marker = root.join(".roblox");
            if exists(&marker) && (symlink(&marker) || !marker.is_file()) {
                bail!(".roblox must be a regular file")
            }
            if !marker.exists() {
                fs::write(marker, "")?
            }
            let configured = !configured(root, "submodule.rblx-harness.path")?.is_empty()
                || !configured(root, "submodule.rblx-harness.url")?.is_empty();
            let mode = if configured || indexed(root)? {
                if !registered(root)? {
                    bail!(
                        "rblx-harness submodule must use path rblx-harness and URL {}",
                        URL
                    )
                }
                if symlink(&dest) {
                    bail!("rblx-harness submodule path must not be a symlink")
                }
                if valid(&dest) {
                    "submodule-ready"
                } else {
                    update(root)?;
                    if !valid(&dest) {
                        bail!("initialized rblx-harness submodule is invalid")
                    }
                    "submodule-initialized"
                }
            } else {
                if exists(&dest) {
                    bail!("rblx-harness exists but is not a registered Git submodule")
                }
                if exists(&root.join(".rblx-harness")) {
                    bail!("legacy hidden harness dependency exists; remove it before setup")
                }
                git(root, &["submodule", "add", "--", URL], true)?;
                if !registered(root)? {
                    bail!("rblx-harness Git submodule registration failed")
                }
                if !valid(&dest) {
                    bail!("installed rblx-harness submodule is invalid")
                }
                "submodule-installed"
            };
            println!("dependency-setup|READY|mode={}|path=rblx-harness", mode);
            Ok(0)
        }
        _ => bail!("unknown dependency command: {}", command),
    }
}
fn refused_name(n: &str) -> i32 {
    println!("create_boilerplate: REFUSED\n\n{}|GATE2|name is not one safe path component|use letters and digits, beginning with a letter",n);
    2
}
fn test_text(spec: &str) -> String {
    frame(BOILER, "TEST_FRAME").replace("{what}","state one question and its stopping condition").replace("{how}","In stopped Edit set RunId and confirmed Ready, enable, then MCP Play; collect with studio output.").replace("{id}",spec).replace("{{","{").replace("}}","}")
}
/// One half of a LIVE pair. Both halves pass `check studio`; they run only in a Studio
/// playtest after an agent sets `RunId` on them.
fn live_text(spec: &str, half: &str) -> String {
    LIVE_FRAME
        .replace("{spec}", spec)
        .replace("{half}", &half.to_lowercase())
        .replace("{Half}", half)
}
/// `module --test` against Studio: one batch creates the Tests folders when absent and the
/// driver scripts; TestSupport is pushed beside each when absent. A LIVE test is a pair: a
/// Script under ServerScriptService.Tests and a LocalScript under the client Tests folder, both
/// named after the test. Prints each script's digest. Nothing is written to disk.
fn test_module_studio(
    root: &Path,
    spec: &str,
    place: Option<&str>,
    side: Option<&str>,
    studio_id: &str,
    mcp_cmd: Option<&str>,
) -> Result<i32> {
    use crate::organize;
    use crate::studio_link::{AttributeValue, BatchEntry, Create, SetAttribute, StudioRpc};
    let re = regex::Regex::new(r"^(Fix|Diagnose|Measure|LIVE)\.[A-Za-z0-9]+$")?;
    if !re.is_match(spec) {
        println!("create_boilerplate: REFUSED\n\n{}|DEBUG2|test name is <Mode>.<Name>|Fix.Shop, Diagnose.Pets, LIVE.Shop",spec);
        return Ok(2);
    }
    let Some(place) = place else {
        println!("create_boilerplate: REFUSED\n\n{}|DEBUG2|--place required|the place must match the open Studio",spec);
        return Ok(2);
    };
    if !safe(place) || !matches!(side, None | Some("server") | Some("client")) {
        return Ok(refused_name(place));
    }
    let live = spec.starts_with("LIVE.");
    if live && side.is_some() {
        println!("create_boilerplate: REFUSED\n\n{spec}|DEBUG2|LIVE creates a server and client pair|omit --side");
        return Ok(2);
    }
    const SERVER: (&str, &str, &[&str]) =
        (organize::SERVER_TESTS, "Script", &["ServerScriptService", "Tests"]);
    const CLIENT: (&str, &str, &[&str]) = (
        organize::CLIENT_TESTS,
        "LocalScript",
        &["StarterPlayer", "StarterPlayerScripts", "Tests"],
    );
    // (Tests folder, class, parent names, source) per script to create.
    let halves: Vec<(&str, &str, &[&str], String)> = if live {
        vec![
            (SERVER.0, SERVER.1, SERVER.2, live_text(spec, "Server")),
            (CLIENT.0, CLIENT.1, CLIENT.2, live_text(spec, "Client")),
        ]
    } else if side == Some("client") {
        vec![(CLIENT.0, CLIENT.1, CLIENT.2, test_text(spec))]
    } else {
        vec![(SERVER.0, SERVER.1, SERVER.2, test_text(spec))]
    };
    let expected = organize::mapped_place_id(root, place)?;
    let mut rpc = StudioRpc::new(mcp_cmd, 120)?;
    let studio = organize::select_studio(&mut rpc, expected, Some(studio_id))?;
    rpc.set_target(&studio);
    rpc.set_datamodel("Edit");
    let script_path = |tests: &str| format!("{tests}/{}", crate::studio_write::escape_segment(spec));
    let mut paths = Vec::new();
    for (tests, ..) in &halves {
        paths.extend([tests.to_string(), script_path(tests), format!("{tests}/TestSupport")]);
    }
    let probes = organize::probe(&mut rpc, &paths, expected)?;
    let present = |p: &str| probes.get(p).is_some_and(|e| e.status != "missing");
    if let Some((tests, ..)) = halves.iter().find(|(tests, ..)| present(&script_path(tests))) {
        println!(
            "create_boilerplate: REFUSED|test exists at {}; preserve source and edit explicitly",
            script_path(tests)
        );
        return Ok(2);
    }
    let mut batch = Vec::new();
    let mut attributes = Vec::new();
    for (tests, ..) in &halves {
        if present(tests) {
            if probes[*tests].class_name.as_deref() != Some("Folder") {
                println!("create_boilerplate: REFUSED|{tests} is not a Folder");
                return Ok(2);
            }
            continue;
        }
        let (grand, _) = tests.rsplit_once('/').unwrap();
        batch.push(BatchEntry {
            instance_path: tests.to_string(),
            expected_digest: None,
            new_text: String::new(),
            create: Some(Create {
                class_name: crate::studio_link::FOLDER_CLASS.into(),
                parent: grand.into(),
            }),
        });
        attributes.push(SetAttribute {
            instance_path: tests.to_string(),
            name: organize::MANAGED.into(),
            value: AttributeValue::Bool(true),
        });
        attributes.push(SetAttribute {
            instance_path: tests.to_string(),
            name: organize::PLACE.into(),
            value: AttributeValue::String(place.into()),
        });
    }
    for (tests, class_name, _, text) in &halves {
        batch.push(BatchEntry {
            instance_path: script_path(tests),
            expected_digest: None,
            new_text: text.clone(),
            create: Some(Create {
                class_name: class_name.to_string(),
                parent: tests.to_string(),
            }),
        });
    }
    organize::commit(&mut rpc, &batch, &attributes)?;
    let mut lines = Vec::new();
    for (tests, class_name, parent, text) in &halves {
        let mut pushed = "present".to_string();
        if !present(&format!("{tests}/TestSupport")) {
            let harness = crate::gates::harness_root();
            let packages = crate::transfer::discover(&harness)?;
            let package = crate::transfer::resolve(&packages, "TestSupport")?.clone();
            let parent: Vec<String> = parent.iter().map(|s| s.to_string()).collect();
            let revision = crate::transfer::revision(&harness);
            let mut transport = organize::RpcTransport {
                rpc: &mut rpc,
                studio_id: studio.clone(),
            };
            organize::push_package(&mut transport, &package, &parent, &revision)?;
            pushed = "pushed".into();
        }
        lines.push(format!(
            "{}|{class_name}|place={place}|TestSupport={pushed}|digest={}",
            script_path(tests),
            crate::source_digest::digest(text.as_bytes())
        ));
    }
    println!("create_boilerplate: EMITTED\n\n{}", lines.join("\n"));
    Ok(0)
}
fn module(root: &Path, args: &[String]) -> Result<i32> {
    let mut place = None;
    let mut side = None;
    let mut test = None;
    let mut studio_id = None;
    let mut mcp_cmd = None;
    if args == ["--help"] || args == ["-h"] {
        println!("{MODULE_HELP}");
        return Ok(0);
    }
    let mut options = args.chunks_exact(2);
    for pair in &mut options {
        let target = match pair[0].as_str() {
            "--place" => &mut place,
            "--side" => &mut side,
            "--test" => &mut test,
            "--studio-id" => &mut studio_id,
            "--mcp-cmd" => &mut mcp_cmd,
            _ => {
                println!("{MODULE_HELP}");
                return Ok(2);
            }
        };
        *target = Some(pair[1].as_str());
    }
    if !options.remainder().is_empty() {
        println!("{MODULE_HELP}");
        return Ok(2);
    }
    match (test, studio_id) {
        (Some(t), Some(id)) => test_module_studio(root, t, place, side, id, mcp_cmd),
        (Some(t), None) => {
            println!("create_boilerplate: REFUSED\n\n{t}|DEBUG2|--studio-id required|test drivers are created in the open Studio place");
            Ok(2)
        }
        _ => {
            println!("{MODULE_HELP}");
            Ok(2)
        }
    }
}
pub fn run(args: &[OsString]) -> Result<i32> {
    let family = args.first().and_then(|s| s.to_str()).unwrap_or("");
    let mut root = root()?;
    let mut rest = Vec::new();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--root" {
            i += 1;
            root = PathBuf::from(
                args.get(i)
                    .ok_or_else(|| anyhow!("--root requires a value"))?,
            );
        } else {
            rest.push(args[i].to_string_lossy().to_string());
        }
        i += 1
    }
    let result = match family {
        "project" => project(&root, &rest),
        "dependency" => dependency(&root, &rest),
        "module" => module(&root, &rest),
        _ => bail!("unknown scaffold family: {}", family),
    };
    match result {
        Ok(code) => Ok(code),
        Err(e) => {
            eprintln!(
                "{}: ERROR {:#}",
                match family {
                    "project" => "scaffold",
                    "dependency" => "dependency",
                    _ => "create_boilerplate",
                },
                e
            );
            Ok(2)
        }
    }
}
