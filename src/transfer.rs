//! `harness packages`: carry a harness package from `packages/` or `shared/test_support/` into a
//! running Studio as a transient in-memory `.rbxm`, and remove pushed ones. Nothing is written to
//! disk, nothing is read back from Studio except counts and instance paths, and no asset is
//! uploaded. `push --git` extracts one folder of a project commit to a temporary directory
//! removed after the push.
use crate::source_digest::{digest, escape_segment};
use crate::studio_link::StudioRpc;
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::Engine;
use clap::Parser;
use rbx_dom_weak::{
    types::{Attributes, Variant},
    InstanceBuilder, WeakDom,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

/// Largest base64 payload sent in one `execute_luau` call: half the 8 MiB input that spike T1
/// verified.
pub const CHUNK_LIMIT: usize = 4 * 1024 * 1024;
const SOURCE_LIMIT: u64 = 64 * 1024 * 1024;
const DEPTH_LIMIT: usize = 64;
const TEST_SUPPORT: &str = "TestSupport";
/// The set that runs Jest specs, named apart from its `jest` module.
const JEST_SET: &str = "Jest";
/// Source paths of the `Jest` set, in push order: `jest` and `JestGlobals` link into `_Index`.
const JEST_PACKAGES: &[&str] = &[
    "packages/ReplicatedStorage/Packages/_Index",
    "packages/ReplicatedStorage/Packages/jest.luau",
    "packages/ReplicatedStorage/Packages/JestGlobals.luau",
    "packages/ReplicatedStorage/Packages/jest.config.luau",
    "shared/test_support",
];
/// `packages/StarterPlayer` holds these containers one level below the service.
const NESTED_SERVICES: &[&str] = &["StarterPlayer"];

/// One pushable unit: a top-level module or folder of a package container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    /// Instance name in Studio.
    pub name: String,
    /// Harness-relative source path, `/`-joined.
    pub rel: String,
    pub source: PathBuf,
    /// Default parent path from the DataModel.
    pub parent: Vec<String>,
}

/// A package serialized to `.rbxm` bytes, held in memory only.
pub struct Built {
    pub rbxm: Vec<u8>,
    /// Escaped `/`-joined instance path from the package root to each script's digest.
    pub digests: BTreeMap<String, String>,
    pub folders: usize,
    pub skipped: usize,
}

/// Runs one Luau chunk in the selected Studio's stopped Edit datamodel and returns its text.
pub trait Transport {
    fn execute(&mut self, code: &str) -> Result<String>;
}

// ---------------------------------------------------------------------------------------------
// Package discovery

fn script_kind(file: &str) -> Option<(&str, &'static str)> {
    for (suffix, class) in [
        (".server.luau", "Script"),
        (".client.luau", "LocalScript"),
        (".server.lua", "Script"),
        (".client.lua", "LocalScript"),
        (".luau", "ModuleScript"),
        (".lua", "ModuleScript"),
    ] {
        if let Some(stem) = file.strip_suffix(suffix) {
            if !stem.is_empty() {
                return Some((stem, class));
            }
        }
    }
    None
}

fn file_name(path: &Path) -> Result<String> {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .ok_or_else(|| anyhow!("non-UTF-8 file name: {}", path.display()))
}

fn sorted_entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))? {
        let path = entry?.path();
        if !file_name(&path)?.starts_with('.') {
            entries.push(path);
        }
    }
    entries.sort();
    Ok(entries)
}

/// Whether a directory becomes one instance with its own class (a script or a vendored
/// `default.project.json` package) rather than a container of packages.
fn is_instance_dir(dir: &Path) -> bool {
    dir.join("default.project.json").is_file()
        || [
            "init.luau",
            "init.lua",
            "init.server.luau",
            "init.server.lua",
            "init.client.luau",
            "init.client.lua",
        ]
        .iter()
        .any(|n| dir.join(n).is_file())
}

/// The instance name a path in a package container becomes, when it becomes one.
fn unit_name(path: &Path) -> Result<Option<String>> {
    let file = file_name(path)?;
    if path.is_dir() {
        return Ok(Some(file));
    }
    Ok(script_kind(&file).map(|(stem, _)| stem.to_string()))
}

fn collect_level(
    dir: &Path,
    parent: &[String],
    rel: &str,
    depth_to_units: bool,
    out: &mut Vec<Package>,
) -> Result<()> {
    for path in sorted_entries(dir)? {
        let Some(name) = unit_name(&path)? else {
            continue;
        };
        let child_rel = format!("{rel}/{}", file_name(&path)?);
        if depth_to_units || !path.is_dir() || is_instance_dir(&path) {
            out.push(Package {
                name,
                rel: child_rel,
                source: path,
                parent: parent.to_vec(),
            });
        } else {
            let mut next = parent.to_vec();
            next.push(name);
            collect_level(&path, &next, &child_rel, true, out)?;
        }
    }
    Ok(())
}

/// Every pushable unit under `<harness>/packages` plus `TestSupport`.
pub fn discover(harness: &Path) -> Result<Vec<Package>> {
    let mut out = Vec::new();
    let packages = harness.join("packages");
    if packages.is_dir() {
        for service in sorted_entries(&packages)? {
            if !service.is_dir() {
                continue;
            }
            let service_name = file_name(&service)?;
            let rel = format!("packages/{service_name}");
            if NESTED_SERVICES.contains(&service_name.as_str()) {
                for container in sorted_entries(&service)? {
                    if container.is_dir() {
                        let name = file_name(&container)?;
                        collect_level(
                            &container,
                            &[service_name.clone(), name.clone()],
                            &format!("{rel}/{name}"),
                            false,
                            &mut out,
                        )?;
                    }
                }
            } else {
                collect_level(&service, &[service_name.clone()], &rel, false, &mut out)?;
            }
        }
    }
    let support = harness.join("shared/test_support");
    if support.is_dir() {
        out.push(Package {
            name: TEST_SUPPORT.into(),
            rel: "shared/test_support".into(),
            source: support,
            parent: vec!["ReplicatedStorage".into()],
        });
    }
    Ok(out)
}

/// Resolve a bare instance name or a harness-relative path, with or without the script suffix.
pub fn resolve<'a>(packages: &'a [Package], query: &str) -> Result<&'a Package> {
    let query = query.trim_end_matches('/');
    let by_path: Vec<_> = packages
        .iter()
        .filter(|p| {
            let without = p.rel.strip_prefix("packages/").unwrap_or(&p.rel);
            let stem = match p.rel.rsplit_once('/') {
                Some((dir, _)) => format!("{dir}/{}", p.name),
                None => p.name.clone(),
            };
            let stem_without = stem.strip_prefix("packages/").unwrap_or(&stem).to_string();
            [
                p.rel.as_str(),
                without,
                stem.as_str(),
                stem_without.as_str(),
            ]
            .contains(&query)
        })
        .collect();
    if let [one] = by_path.as_slice() {
        return Ok(one);
    }
    let by_name: Vec<_> = packages.iter().filter(|p| p.name == query).collect();
    match by_name.as_slice() {
        [one] => Ok(one),
        [] => bail!("no harness package named {query}; run `harness packages list`"),
        many => bail!(
            "package name {query} is ambiguous; pass one path: {}",
            many.iter()
                .map(|p| p.rel.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// The packages of the set named `query`, in push order, or none when `query` names no set.
fn resolve_set<'a>(packages: &'a [Package], query: &str) -> Result<Option<Vec<&'a Package>>> {
    if query != JEST_SET {
        return Ok(None);
    }
    JEST_PACKAGES
        .iter()
        .map(|rel| {
            packages
                .iter()
                .find(|p| p.rel == *rel)
                .ok_or_else(|| anyhow!("the {JEST_SET} set needs {rel}, which this harness lacks"))
        })
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

// ---------------------------------------------------------------------------------------------
// In-memory .rbxm builder

struct Ctx {
    digests: BTreeMap<String, String>,
    folders: usize,
    skipped: usize,
    bytes: u64,
    /// Package attributes for the first node built, which is the root.
    root: Option<Attributes>,
}

fn read_source(path: &Path, ctx: &mut Ctx) -> Result<String> {
    let len = fs::metadata(path)?.len();
    ctx.bytes += len;
    ensure!(ctx.bytes <= SOURCE_LIMIT, "package source exceeds 64 MiB");
    let raw = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    String::from_utf8(raw).map_err(|_| anyhow!("script is not UTF-8: {}", path.display()))
}

fn script_node(
    class: &str,
    name: &str,
    path: &Path,
    key: &str,
    ctx: &mut Ctx,
) -> Result<InstanceBuilder> {
    let source = read_source(path, ctx)?;
    let sum = digest(source.as_bytes());
    ctx.digests.insert(key.to_string(), sum.clone());
    let attributes = ctx
        .root
        .take()
        .unwrap_or_default()
        .with("HarnessDigest", Variant::String(sum));
    Ok(InstanceBuilder::new(class)
        .with_name(name)
        .with_property("Source", source)
        .with_property("Attributes", attributes))
}

/// A vendored `default.project.json` whose tree only points at a subdirectory.
fn project_target(dir: &Path) -> Result<Option<PathBuf>> {
    let file = dir.join("default.project.json");
    if !file.is_file() {
        return Ok(None);
    }
    let doc: Value = serde_json::from_slice(&fs::read(&file)?)
        .with_context(|| format!("invalid JSON: {}", file.display()))?;
    let tree = doc["tree"].as_object();
    let target = tree
        .filter(|t| t.len() == 1)
        .and_then(|t| t.get("$path"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            anyhow!(
                "unsupported package project (tree must hold only $path): {}",
                file.display()
            )
        })?;
    let rel = Path::new(target);
    ensure!(
        rel.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
        "package project $path leaves its folder: {}",
        file.display()
    );
    Ok(Some(dir.join(rel)))
}

fn model_node(name: &str, value: &Value, ctx: &mut Ctx, depth: usize) -> Result<InstanceBuilder> {
    ensure!(depth <= DEPTH_LIMIT, "model nesting exceeds {DEPTH_LIMIT}");
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("model entry must be an object"))?;
    for key in object.keys() {
        ensure!(
            matches!(key.as_str(), "className" | "name" | "children"),
            "unsupported model field {key}; only className, name and children are carried"
        );
    }
    let class = object
        .get("className")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("model entry needs className"))?;
    ensure!(
        rbx_reflection_database::get()
            .map_err(|e| anyhow!("reflection database: {e}"))?
            .classes
            .contains_key(class),
        "unknown model class {class}"
    );
    if class == "Folder" {
        ctx.folders += 1;
    }
    let mut node = InstanceBuilder::new(class).with_name(name);
    for child in object
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let child_name = child["name"]
            .as_str()
            .ok_or_else(|| anyhow!("model child needs name"))?;
        node.add_child(model_node(child_name, child, ctx, depth + 1)?);
    }
    Ok(node)
}

fn dir_node(
    dir: &Path,
    name: &str,
    key: &str,
    ctx: &mut Ctx,
    depth: usize,
) -> Result<InstanceBuilder> {
    ensure!(
        depth <= DEPTH_LIMIT,
        "package nesting exceeds {DEPTH_LIMIT}: {}",
        dir.display()
    );
    if let Some(target) = project_target(dir)? {
        ensure!(
            target.is_dir(),
            "package project $path is not a folder: {}",
            target.display()
        );
        return dir_node(&target, name, key, ctx, depth + 1);
    }
    let entries = sorted_entries(dir)?;
    let inits: Vec<_> = entries
        .iter()
        .filter(|p| {
            p.is_file()
                && file_name(p)
                    .ok()
                    .and_then(|f| script_kind(&f).map(|(stem, _)| stem == "init"))
                    .unwrap_or(false)
        })
        .collect();
    ensure!(
        inits.len() <= 1,
        "more than one init script in {}",
        dir.display()
    );
    let init = inits.first().map(|p| p.to_path_buf());
    let mut node = match &init {
        Some(path) => {
            let (_, class) = script_kind(&file_name(path)?).unwrap();
            script_node(class, name, path, key, ctx)?
        }
        None => {
            ctx.folders += 1;
            let node = InstanceBuilder::new("Folder").with_name(name);
            match ctx.root.take() {
                Some(attributes) => node.with_property("Attributes", attributes),
                None => node,
            }
        }
    };
    let mut names = BTreeSet::new();
    for path in entries {
        if init.as_ref() == Some(&path) {
            continue;
        }
        let file = file_name(&path)?;
        let child = if path.is_dir() {
            let child_key = format!("{key}/{}", escape_segment(&file));
            Some((
                file.clone(),
                dir_node(&path, &file, &child_key, ctx, depth + 1)?,
            ))
        } else if let Some((stem, class)) = script_kind(&file) {
            let child_key = format!("{key}/{}", escape_segment(stem));
            Some((
                stem.to_string(),
                script_node(class, stem, &path, &child_key, ctx)?,
            ))
        } else if let Some(stem) = file.strip_suffix(".model.json").filter(|s| !s.is_empty()) {
            let doc: Value = serde_json::from_slice(&fs::read(&path)?)
                .with_context(|| format!("invalid JSON: {}", path.display()))?;
            Some((
                stem.to_string(),
                model_node(stem, &doc, ctx, depth + 1)
                    .with_context(|| format!("in {}", path.display()))?,
            ))
        } else {
            ctx.skipped += 1;
            None
        };
        if let Some((child_name, builder)) = child {
            ensure!(
                names.insert(child_name.clone()),
                "two entries become {child_name} in {}",
                dir.display()
            );
            node.add_child(builder);
        }
    }
    Ok(node)
}

/// Serialize one package to `.rbxm` bytes in memory.
pub fn build(package: &Package, revision: &str) -> Result<Built> {
    let mut ctx = Ctx {
        digests: BTreeMap::new(),
        folders: 0,
        skipped: 0,
        bytes: 0,
        root: Some(
            Attributes::new()
                .with("HarnessPackage", Variant::String(package.name.clone()))
                .with("HarnessRevision", Variant::String(revision.to_string())),
        ),
    };
    let key = escape_segment(&package.name);
    let root = if package.source.is_dir() {
        dir_node(&package.source, &package.name, &key, &mut ctx, 0)?
    } else {
        let file = file_name(&package.source)?;
        let (_, class) =
            script_kind(&file).ok_or_else(|| anyhow!("not a script file: {}", package.rel))?;
        script_node(class, &package.name, &package.source, &key, &mut ctx)?
    };
    let dom = WeakDom::new(root);
    let mut rbxm = Vec::new();
    rbx_binary::to_writer(&mut rbxm, &dom, &[dom.root_ref()])
        .map_err(|e| anyhow!("rbxm serialization failed for {}: {e}", package.rel))?;
    Ok(Built {
        rbxm,
        digests: ctx.digests,
        folders: ctx.folders,
        skipped: ctx.skipped,
    })
}

/// The note for an open place whose pushed `TestSupport` differs from this harness's. `rpc`
/// targets the Studio `studio`.
pub(crate) fn stale_support(rpc: &mut StudioRpc, place: &str, studio: &str) -> Result<Option<String>> {
    let units = discover(&crate::gates::harness_root())?;
    let Some(package) = units.iter().find(|p| p.name == TEST_SUPPORT) else {
        return Ok(None);
    };
    let parent = package.parent.join("/");
    let wanted: BTreeMap<String, String> = build(package, "")?
        .digests
        .into_iter()
        .map(|(path, digest)| (format!("{parent}/{path}"), digest))
        .collect();
    let held = rpc.read_digests(&wanted.keys().cloned().collect::<Vec<_>>())?;
    if held.values().all(Vec::is_empty) {
        return Ok(None);
    }
    let same = |path: &String, digest: &String| held.get(path).is_some_and(|found| found == &[digest.clone()]);
    let differ = wanted.iter().filter(|(path, digest)| !same(path, digest)).count();
    Ok((differ > 0).then(|| {
        format!(
            "harness-package:{place}|STALE|{TEST_SUPPORT}: {differ} of {} scripts differ from this harness; run `harness packages push {TEST_SUPPORT} --studio-id {studio} --replace`",
            wanted.len()
        )
    }))
}

/// The harness commit, marked `+dirty` when package sources differ from it.
pub fn revision(harness: &Path) -> String {
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(harness)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let Some(head) = git(&["rev-parse", "HEAD"]).filter(|h| !h.is_empty()) else {
        return "unknown".into();
    };
    match git(&[
        "status",
        "--porcelain",
        "--",
        "packages",
        "shared/test_support",
    ]) {
        Some(status) if status.is_empty() => head,
        _ => format!("{head}+dirty"),
    }
}

// ---------------------------------------------------------------------------------------------
// Chunked transfer and commit

/// Pure Luau helpers shared by the commit call; tests run them under Lute.
pub(crate) const LUAU_HELPERS: &str = r#"
local function DecodeBase64(Text: string): buffer?
	local Alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
	local Map = {}
	for Index = 1, 64 do
		Map[string.byte(Alphabet, Index)] = Index - 1
	end
	if #Text % 4 ~= 0 then
		return nil
	end
	local Pad = if string.sub(Text, -2) == "==" then 2 elseif string.sub(Text, -1) == "=" then 1 else 0
	local OutLength = (#Text // 4) * 3 - Pad
	local Out = buffer.create(OutLength)
	local Offset = 0
	for Index = 1, #Text, 4 do
		local A, B, C, D = string.byte(Text, Index, Index + 3)
		local VA, VB = Map[A], Map[B]
		local VC = if C == 61 then 0 else Map[C]
		local VD = if D == 61 then 0 else Map[D]
		if VA == nil or VB == nil or VC == nil or VD == nil then
			return nil
		end
		local Value = VA * 262144 + VB * 4096 + VC * 64 + VD
		if Offset < OutLength then buffer.writeu8(Out, Offset, Value // 65536) Offset += 1 end
		if Offset < OutLength then buffer.writeu8(Out, Offset, (Value // 256) % 256) Offset += 1 end
		if Offset < OutLength then buffer.writeu8(Out, Offset, Value % 256) Offset += 1 end
	end
	return Out
end

local function Digest(Source: string): string
	local Text = (string.gsub(Source, "\r\n", "\n"))
	local Hash = 2166136261
	for Start = 1, #Text, 1024 do
		for _, Byte in { string.byte(Text, Start, math.min(Start + 1023, #Text)) } do
			Hash = bit32.bxor(Hash, Byte)
			Hash = (bit32.lshift(Hash, 24) + Hash * 403) % 4294967296
		end
	end
	return string.format("fnv1a32:%08x:%d", Hash, #Text)
end

local function Escape(Name: string): string
	return (string.gsub(Name, ".", function(Character)
		local Byte = string.byte(Character)
		if Byte < 32 or Byte > 126 or Character == "%" or Character == "/" or Character == "|" then
			return string.format("%%%02X", Byte)
		end
		return nil
	end))
end
"#;

const COMMIT_BODY: &str = r#"
local HttpService = game:GetService("HttpService")
local RunService = game:GetService("RunService")
local SerializationService = game:GetService("SerializationService")
local ChangeHistoryService = game:GetService("ChangeHistoryService")
local Spec = HttpService:JSONDecode(__SPEC__)

local Slots = shared.__HarnessTransfer
local Slot = if type(Slots) == "table" then Slots[Spec.id] else nil
if type(Slots) == "table" then
	Slots[Spec.id] = nil
	if next(Slots) == nil then
		shared.__HarnessTransfer = nil
	end
end

local function Fail(Reason: string, Detail: any): string
	return HttpService:JSONEncode({ status = "error", reason = Reason, detail = Detail })
end

if RunService:IsRunning() then
	return Fail("not-edit", "Select stopped Edit")
end
if type(Slot) ~= "table" or Slot.Count ~= Spec.chunks or #Slot.Parts ~= Spec.chunks then
	return Fail("incomplete", "transfer slot is missing chunks")
end
local Bytes = DecodeBase64(table.concat(Slot.Parts))
Slot = nil
if Bytes == nil or buffer.len(Bytes) ~= Spec.bytes then
	return Fail("decode", "payload length or alphabet mismatch")
end
local Loaded, Roots = pcall(SerializationService.DeserializeInstancesAsync, SerializationService, Bytes)
if not Loaded then
	return Fail("deserialize", tostring(Roots))
end
if #Roots ~= 1 or Roots[1].Name ~= Spec.name then
	for _, Root in Roots do
		Root:Destroy()
	end
	return Fail("roots", #Roots)
end
local Root = Roots[1]

local Seen, Mismatched, Extra, Matched, Folders = {}, {}, {}, 0, 0
local function Walk(Item: Instance, Path: string)
	if Item:IsA("LuaSourceContainer") then
		Seen[Path] = true
		local Want = Spec.digests[Path]
		local Got = Digest((Item :: any).Source)
		if Want == nil then
			table.insert(Extra, Path)
		elseif Got ~= Want or Item:GetAttribute("HarnessDigest") ~= Want then
			table.insert(Mismatched, Path)
		else
			Matched += 1
		end
	elseif Item:IsA("Folder") then
		Folders += 1
	end
	for _, Child in Item:GetChildren() do
		Walk(Child, Path .. "/" .. Escape(Child.Name))
	end
end
Walk(Root, Escape(Root.Name))
local Missing = {}
for Path in Spec.digests do
	if not Seen[Path] then
		table.insert(Missing, Path)
	end
end
if #Mismatched > 0 or #Missing > 0 or #Extra > 0
	or (Spec.revision ~= "" and (Root:GetAttribute("HarnessPackage") ~= Spec.name
		or Root:GetAttribute("HarnessRevision") ~= Spec.revision)) then
	Root:Destroy()
	table.sort(Mismatched)
	table.sort(Missing)
	table.sort(Extra)
	return Fail("digest", {
		mismatched = #Mismatched, missing = #Missing, extra = #Extra,
		first = Mismatched[1] or Missing[1] or Extra[1],
	})
end

local Parent: Instance = game
local Absent = nil
for Index, Segment in Spec.parent do
	local Match = nil
	for _, Child in Parent:GetChildren() do
		if Child.Name == Segment then
			if Match then
				Root:Destroy()
				return Fail("ambiguous-parent", Segment)
			end
			Match = Child
		end
	end
	if Match == nil and Index == 1 then
		local Found, Service = pcall(game.GetService, game, Segment)
		Match = if Found then Service else nil
	end
	if Match == nil then
		if Index == 1 then
			Root:Destroy()
			return Fail("missing-service", Segment)
		end
		Absent = Index
		break
	end
	Parent = Match
end

local Existing = {}
if Absent == nil then
	for _, Child in Parent:GetChildren() do
		if Child.Name == Spec.name then
			table.insert(Existing, Child)
		end
	end
end
if #Existing > 1 then
	Root:Destroy()
	return Fail("ambiguous-target", #Existing)
end
if #Existing == 1 and not Spec.replace then
	Root:Destroy()
	return Fail("target-exists", "pass --replace to swap it")
end

local Began, Recording = pcall(ChangeHistoryService.TryBeginRecording, ChangeHistoryService, "HarnessPackagePush")
if not Began then
	Recording = nil
end
local Backup = Existing[1]
local Created = {}
local Swapped, SwapError = pcall(function()
	if Absent ~= nil then
		for Index = Absent, #Spec.parent do
			local Folder = Instance.new("Folder")
			Folder.Name = Spec.parent[Index]
			Folder.Parent = Parent
			table.insert(Created, Folder)
			Parent = Folder
		end
	end
	if Backup then
		Backup.Parent = nil
	end
	Root.Parent = Parent
end)
if not Swapped then
	Root:Destroy()
	if Backup then
		pcall(function()
			Backup.Parent = Parent
		end)
	end
	if Created[1] then
		Created[1]:Destroy()
	end
	if Recording then
		pcall(ChangeHistoryService.FinishRecording, ChangeHistoryService, Recording, Enum.FinishRecordingOperation.Cancel)
	end
	return Fail("parent", tostring(SwapError))
end
if Backup then
	Backup:Destroy()
end
if Recording then
	pcall(ChangeHistoryService.FinishRecording, ChangeHistoryService, Recording, Enum.FinishRecordingOperation.Commit)
end
local CreatedNames = {}
for _, Folder in Created do
	table.insert(CreatedNames, Folder.Name)
end
return HttpService:JSONEncode({
	status = "pushed", path = Root:GetFullName(), scripts = Matched, folders = Folders,
	replaced = Backup ~= nil, created = CreatedNames,
})
"#;

/// A Luau long string holding `text` verbatim.
fn long_string(text: &str) -> String {
    let mut level = 0;
    loop {
        let close = format!("]{}]", "=".repeat(level));
        if !text.contains(&close) {
            let eq = "=".repeat(level);
            return format!("[{eq}[{text}]{eq}]");
        }
        level += 1;
    }
}

fn chunk_code(id: &str, index: usize, count: usize, chunk: &str) -> String {
    format!(
        "local Slots = shared.__HarnessTransfer or {{}}\n\
         shared.__HarnessTransfer = Slots\n\
         if {index} == 1 then Slots[\"{id}\"] = {{ Count = {count}, Parts = {{}} }} end\n\
         local Slot = Slots[\"{id}\"]\n\
         assert(Slot and Slot.Count == {count}, \"harness-transfer: slot missing\")\n\
         assert(#Slot.Parts == {index} - 1, \"harness-transfer: chunk out of order\")\n\
         Slot.Parts[{index}] = \"{chunk}\"\n\
         return \"harness-transfer:{index}/{count}\"\n"
    )
}

fn clear_code(id: &str) -> String {
    format!(
        "local Slots = shared.__HarnessTransfer\n\
         if type(Slots) == \"table\" then\n\tSlots[\"{id}\"] = nil\n\
         \tif next(Slots) == nil then shared.__HarnessTransfer = nil end\nend\n\
         return \"harness-transfer:cleared\"\n"
    )
}

/// What to push and where. An empty `revision` marks a model: its root carries no harness
/// package attributes and it must hold no scripts.
pub struct PushRequest<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub revision: &'a str,
    pub parent: &'a [String],
    pub replace: bool,
    pub chunk_limit: usize,
}

fn commit_code(request: &PushRequest, built: &Built, chunks: usize) -> Result<String> {
    let spec = json!({
        "id": request.id,
        "name": request.name,
        "revision": request.revision,
        "parent": request.parent,
        "replace": request.replace,
        "chunks": chunks,
        "bytes": built.rbxm.len(),
        "digests": built.digests,
    });
    Ok(format!(
        "{LUAU_HELPERS}{}",
        COMMIT_BODY.replace("__SPEC__", &long_string(&serde_json::to_string(&spec)?))
    ))
}

fn json_in(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(text.get(start..=end)?).ok()
}

/// Send the `.rbxm` in base64 chunks into `shared.__HarnessTransfer[id]`, then commit it in one
/// call that decodes, deserializes, checks digests, parents and clears the slot.
pub fn push(transport: &mut dyn Transport, request: &PushRequest, built: &Built) -> Result<Value> {
    ensure!(
        !request.id.is_empty() && request.id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "transfer id must be ASCII letters and digits"
    );
    ensure!(
        request.chunk_limit > 0 && request.chunk_limit <= CHUNK_LIMIT,
        "chunk limit out of range"
    );
    let encoded = base64::engine::general_purpose::STANDARD.encode(&built.rbxm);
    let chunks: Vec<&str> = encoded
        .as_bytes()
        .chunks(request.chunk_limit)
        .map(|c| std::str::from_utf8(c).expect("base64 is ASCII"))
        .collect();
    let count = chunks.len().max(1);
    let chunks = if chunks.is_empty() { vec![""] } else { chunks };
    for (offset, chunk) in chunks.iter().enumerate() {
        let index = offset + 1;
        let sent = transport
            .execute(&chunk_code(request.id, index, count, chunk))
            .and_then(|reply| {
                ensure!(
                    reply.contains(&format!("harness-transfer:{index}/{count}")),
                    "chunk {index}/{count} was not acknowledged: {}",
                    reply.chars().take(200).collect::<String>()
                );
                Ok(())
            });
        if let Err(error) = sent {
            let _ = transport.execute(&clear_code(request.id));
            return Err(error.context(format!(
                "transfer of {} stopped; slot cleared",
                request.name
            )));
        }
    }
    let reply = match transport.execute(&commit_code(request, built, count)?) {
        Ok(reply) => reply,
        Err(error) => {
            let _ = transport.execute(&clear_code(request.id));
            return Err(error.context(format!(
                "commit of {} has an unknown outcome; inspect {} in Studio before retrying",
                request.name,
                request.parent.join(".")
            )));
        }
    };
    let result = json_in(&reply).ok_or_else(|| {
        anyhow!(
            "commit returned no result: {}",
            reply.chars().take(200).collect::<String>()
        )
    })?;
    if result["status"] != "pushed" {
        bail!(
            "push of {} refused: {} {}",
            request.name,
            result["reason"].as_str().unwrap_or("unknown"),
            result["detail"]
        );
    }
    let mut result = result;
    result["chunks"] = json!(count);
    result["bytes"] = json!(built.rbxm.len());
    Ok(result)
}

/// Finds every tagged root, resolves the request against them and unparents the chosen ones. A
/// refusal names the cause and removes nothing. `TryBeginRecording` returns nil inside a connector
/// call, whose own recording already makes the call one undo step.
const REMOVE_BODY: &str = r#"
local HttpService = game:GetService("HttpService")
local RunService = game:GetService("RunService")
local ChangeHistoryService = game:GetService("ChangeHistoryService")
local Spec = HttpService:JSONDecode(__SPEC__)
local PLACE_SERVICES = {
	"Workspace", "Lighting", "MaterialService", "ReplicatedFirst", "ReplicatedStorage",
	"ServerScriptService", "ServerStorage", "StarterGui", "StarterPack", "StarterPlayer",
	"Teams", "SoundService", "Chat", "TextChatService", "LocalizationService", "TestService",
}

local function Fail(Reason: string, Detail: any): string
	return HttpService:JSONEncode({ status = "error", reason = Reason, detail = Detail })
end

if RunService:IsRunning() then
	return Fail("not-edit", "Select stopped Edit")
end

local function ServiceOf(Name: string): Instance?
	local Found, Service = pcall(game.GetService, game, Name)
	return if Found then Service else nil
end

local Roots = {}
local function Collect(Item: Instance)
	for _, Child in Item:GetChildren() do
		if Child:GetAttribute("HarnessPackage") ~= nil then
			table.insert(Roots, Child)
		elseif Child:GetAttribute("HarnessBackup") ~= true then
			Collect(Child)
		end
	end
end
for _, Name in PLACE_SERVICES do
	local Service = ServiceOf(Name)
	if Service then
		Collect(Service)
	end
end

local function PlaceOf(Path: { string }?): Instance?
	local Current = if Path and Path[1] then ServiceOf(Path[1]) else nil
	for Index = 2, if Path then #Path else 0 do
		Current = if Current then Current:FindFirstChild((Path :: { string })[Index]) else nil
	end
	return Current
end

local Chosen, Missing = {}, {}
if Spec.all then
	Chosen = Roots
end
for _, Target in Spec.targets do
	local Place = PlaceOf(Target.parent)
	local Found, Paths = {}, {}
	for _, Root in Roots do
		if Root:GetAttribute("HarnessPackage") == Target.name
			and (not Target.exact or Root.Parent == Place) then
			table.insert(Found, Root)
			table.insert(Paths, Root:GetFullName())
		end
	end
	if #Found > 1 then
		return Fail("ambiguous", Paths)
	elseif Found[1] then
		table.insert(Chosen, Found[1])
	else
		local Untagged = if Place then Place:FindFirstChild(Target.name) else nil
		if Untagged then
			return Fail("untagged", Untagged:GetFullName())
		end
		table.insert(Missing, Target.name)
	end
end

local Removed = {}
for _, Root in Chosen do
	local Scripts = if Root:IsA("LuaSourceContainer") then 1 else 0
	for _, Descendant in Root:GetDescendants() do
		if Descendant:IsA("LuaSourceContainer") then
			Scripts += 1
		end
	end
	table.insert(Removed, {
		name = Root:GetAttribute("HarnessPackage"), path = Root:GetFullName(), scripts = Scripts,
	})
end

local Began, Recording = pcall(ChangeHistoryService.TryBeginRecording, ChangeHistoryService, "HarnessPackageRemove")
for _, Root in Chosen do
	Root.Parent = nil
end
if Began and Recording then
	pcall(ChangeHistoryService.FinishRecording, ChangeHistoryService, Recording, Enum.FinishRecordingOperation.Commit)
end
return HttpService:JSONEncode({ status = "removed", removed = Removed, missing = Missing })
"#;

/// One package to remove. `exact` looks only under `parent`; otherwise the tag is looked up in
/// the whole place and `parent` only says where an untagged copy would sit.
pub struct RemoveTarget {
    pub name: String,
    pub parent: Vec<String>,
    pub exact: bool,
}

/// Remove the tagged roots `targets` names, or every tagged root when `all` is set, in one call.
/// Returns the removed roots and the names no root carries. A refused request removes nothing.
pub fn remove(
    transport: &mut dyn Transport,
    targets: &[RemoveTarget],
    all: bool,
) -> Result<Value> {
    let targets: Vec<Value> = targets
        .iter()
        .map(|t| json!({"name": t.name, "parent": t.parent, "exact": t.exact}))
        .collect();
    let spec = serde_json::to_string(&json!({"targets": targets, "all": all}))?;
    let reply = transport
        .execute(&REMOVE_BODY.replace("__SPEC__", &long_string(&spec)))
        .context("the removal has an unknown outcome; inspect the place before retrying")?;
    let result = json_in(&reply).ok_or_else(|| {
        anyhow!(
            "remove returned no result: {}",
            reply.chars().take(200).collect::<String>()
        )
    })?;
    if result["status"] == "removed" {
        return Ok(result);
    }
    let detail = &result["detail"];
    match result["reason"].as_str().unwrap_or("unknown") {
        "untagged" => bail!(
            "{} does not carry this package's HarnessPackage attribute",
            detail.as_str().unwrap_or("")
        ),
        "ambiguous" => bail!(
            "several roots carry this package; pass --parent: {}",
            detail
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        reason => bail!("{reason} {detail}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Studio adapter. Keep Studio access behind these two functions so the client can move.

struct StudioTransport {
    rpc: crate::studio::StudioRpc,
    studio_id: String,
}

impl Transport for StudioTransport {
    fn execute(&mut self, code: &str) -> Result<String> {
        self.rpc.execute_write(code, &self.studio_id)
    }
}

fn studio_transport(mcp_cmd: Option<&str>, studio_id: &str) -> Result<StudioTransport> {
    let mut rpc = crate::studio::StudioRpc::new(mcp_cmd, 120)?;
    let studios = rpc.list_studios()?;
    let studio = studios
        .iter()
        .find(|s| s["id"] == studio_id)
        .ok_or_else(|| anyhow!("studio_id is not in the current Studio list"))?;
    ensure!(
        studio["mode"] != "Play",
        "Stop the playtest; packages push and remove need stopped Edit"
    );
    crate::studio_link::check_writable(studio)?;
    Ok(StudioTransport {
        rpc,
        studio_id: studio_id.to_string(),
    })
}

// ---------------------------------------------------------------------------------------------
// CLI

#[derive(Parser)]
#[command(name = "packages push")]
struct PushArgs {
    /// Package name, harness-relative path, TestSupport, or Jest for TestSupport and the bundled
    /// Jest packages.
    name: Option<String>,
    /// Push every package and TestSupport to its default parent.
    #[arg(long)]
    all: bool,
    #[arg(long)]
    studio_id: String,
    /// Instance path from the DataModel: a JSON array of names, a `/` path or a dot path.
    #[arg(long)]
    parent: Option<String>,
    /// Swap an existing instance of the same name.
    #[arg(long)]
    replace: bool,
    #[arg(long)]
    mcp_cmd: Option<String>,
    /// Push `<dir>` (or one script file) as committed at `<rev>` in the project's Git
    /// repository, as `git show <rev>:<dir>` names it. Needs --parent.
    #[arg(long, conflicts_with = "all", requires = "parent")]
    git: Option<String>,
}

#[derive(Parser)]
#[command(name = "packages remove")]
struct RemoveArgs {
    /// Package name or harness-relative path, or Jest for the whole set.
    #[arg(required_unless_present = "all", conflicts_with = "all")]
    name: Option<String>,
    /// Remove every root that carries the HarnessPackage attribute.
    #[arg(long)]
    all: bool,
    #[arg(long)]
    studio_id: String,
    /// Instance path of the package's parent, when several roots carry its name.
    #[arg(long, conflicts_with = "all")]
    parent: Option<String>,
    #[arg(long)]
    mcp_cmd: Option<String>,
}

fn git_bytes(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .context("cannot run git")?;
    ensure!(
        out.status.success(),
        "git {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim()
    );
    Ok(out.stdout)
}

/// A package read from `<rev>:<dir>` of the Git repository holding `root`, extracted under
/// `scratch`. Returns the package and the resolved commit. The name defaults to the last
/// path component, without the script suffix for a file.
pub fn git_package(
    root: &Path,
    spec: &str,
    name: Option<&str>,
    scratch: &Path,
) -> Result<(Package, String)> {
    let (rev, dir) = spec
        .split_once(':')
        .filter(|(rev, dir)| !rev.is_empty() && !dir.is_empty())
        .ok_or_else(|| anyhow!("--git takes <rev>:<dir>, such as HEAD:plugins/Tool/src"))?;
    let dir = dir.trim_matches('/');
    ensure!(
        Path::new(dir)
            .components()
            .all(|c| matches!(c, Component::Normal(_))),
        "--git path must be repository-relative without '..'"
    );
    let text = |bytes: Vec<u8>| String::from_utf8_lossy(&bytes).trim().to_string();
    let repo = PathBuf::from(text(git_bytes(root, &["rev-parse", "--show-toplevel"])?));
    let commit = text(git_bytes(
        &repo,
        &["rev-parse", "--verify", &format!("{rev}^{{commit}}")],
    )?);
    let object = format!("{commit}:{dir}");
    let kind = text(git_bytes(&repo, &["cat-file", "-t", &object])?);
    let listing = match kind.as_str() {
        "tree" => git_bytes(&repo, &["ls-tree", "-r", "-z", &commit, "--", dir])?,
        "blob" => git_bytes(&repo, &["ls-tree", "-z", &commit, "--", dir])?,
        other => bail!("{spec} is a Git {other}, not a folder or file"),
    };
    let mut bytes = 0usize;
    for row in listing.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let row = std::str::from_utf8(row).context("non-UTF-8 path in Git tree")?;
        let (meta, path) = row
            .split_once('\t')
            .ok_or_else(|| anyhow!("unexpected git ls-tree row"))?;
        // Regular files only: symlinks and submodules stay out.
        if !matches!(meta.split(' ').next(), Some("100644" | "100755")) {
            continue;
        }
        ensure!(
            Path::new(path)
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
            "unexpected Git path {path}"
        );
        let data = git_bytes(&repo, &["cat-file", "blob", &format!("{commit}:{path}")])?;
        bytes += data.len();
        ensure!(bytes as u64 <= SOURCE_LIMIT, "package source exceeds 64 MiB");
        let target = scratch.join(path);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::write(&target, data)?;
    }
    let source = scratch.join(dir);
    ensure!(source.exists(), "{spec} holds no regular files");
    let last = file_name(&source)?;
    let derived = if kind == "blob" {
        script_kind(&last)
            .map(|(stem, _)| stem.to_string())
            .ok_or_else(|| anyhow!("{spec} is not a script file"))?
    } else {
        last
    };
    let package = Package {
        name: name.map_or(derived, str::to_string),
        rel: spec.to_string(),
        source,
        parent: Vec::new(),
    };
    Ok((package, commit))
}

/// `--parent` in the shared instance-path grammar: a JSON array of names, a `/` path, or a dot
/// path split at every dot.
fn parse_parent(text: &str) -> Result<Vec<String>> {
    crate::lsp::paths::container_names(text).map_err(|e| anyhow!("--parent: {e:#}"))
}

pub fn run(args: &[OsString]) -> Result<i32> {
    let help = crate::family_help("packages").unwrap_or_default();
    match args.first().and_then(|a| a.to_str()) {
        Some("list") => {
            ensure!(args.len() == 1, "usage: harness packages list");
            let packages = discover(&crate::gates::harness_root())?;
            for package in &packages {
                println!(
                    "{}|{}|{}",
                    package.name,
                    package.rel,
                    package.parent.join(".")
                );
            }
            if let Some(set) = resolve_set(&packages, JEST_SET)? {
                let names: Vec<_> = set.iter().map(|p| p.name.as_str()).collect();
                println!("{JEST_SET}|set|{}", names.join(","));
            }
            Ok(0)
        }
        Some("push") => run_push(&args[1..]),
        Some("remove") => run_remove(&args[1..]),
        Some("record") => crate::packages::run_record(&args[1..]),
        Some("status") => crate::packages::run_status(&args[1..]),
        _ => {
            print!("{help}");
            Ok(
                if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
                    0
                } else {
                    2
                },
            )
        }
    }
}

fn run_push(args: &[OsString]) -> Result<i32> {
    let mut argv = vec![OsString::from("packages push")];
    argv.extend_from_slice(args);
    let a = match PushArgs::try_parse_from(argv) {
        Ok(v) => v,
        Err(e) => {
            e.print()?;
            return Ok(if e.use_stderr() { 2 } else { 0 });
        }
    };
    ensure!(
        a.all != (a.name.is_some() || a.git.is_some()),
        "pass one package name, --git or --all"
    );
    ensure!(
        !(a.all && a.parent.is_some()),
        "--parent applies to one package; omit it with --all"
    );
    let harness = crate::gates::harness_root();
    let scratch = tempfile::tempdir()?;
    let (packages, revision) = match &a.git {
        Some(spec) => {
            let root = std::env::current_dir()?;
            let (package, commit) = git_package(&root, spec, a.name.as_deref(), scratch.path())?;
            (vec![package], format!("git:{commit}"))
        }
        None => (discover(&harness)?, revision(&harness)),
    };
    let selected: Vec<&Package> = match (&a.name, &a.git) {
        (Some(name), None) => match resolve_set(&packages, name)? {
            Some(set) => {
                ensure!(a.parent.is_none(), "--parent applies to one package, not a set");
                set
            }
            None => vec![resolve(&packages, name)?],
        },
        _ => packages.iter().collect(),
    };
    let parent = a.parent.as_deref().map(parse_parent).transpose()?;
    let mut transport = studio_transport(a.mcp_cmd.as_deref(), &a.studio_id)?;
    let mut failed = 0;
    for package in selected {
        let target = parent.clone().unwrap_or_else(|| package.parent.clone());
        let outcome = build(package, &revision).and_then(|built| {
            let id = uuid::Uuid::new_v4().simple().to_string();
            let request = PushRequest {
                id: &id[..16],
                name: &package.name,
                revision: &revision,
                parent: &target,
                replace: a.replace,
                chunk_limit: CHUNK_LIMIT,
            };
            push(&mut transport, &request, &built).map(|r| (r, built.skipped))
        });
        match outcome {
            Ok((r, skipped)) => println!(
                "packages-push|PUSHED|{}|{}|scripts={} folders={} bytes={} chunks={} replaced={} created={} skipped_files={}",
                package.name,
                r["path"].as_str().unwrap_or(""),
                r["scripts"],
                r["folders"],
                r["bytes"],
                r["chunks"],
                r["replaced"],
                r["created"].as_array().map_or(0, Vec::len),
                skipped
            ),
            Err(error) => {
                failed += 1;
                println!("packages-push|FAILED|{}|{}|{error:#}", package.name, target.join("."));
            }
        }
    }
    Ok(if failed == 0 { 0 } else { 2 })
}

fn run_remove(args: &[OsString]) -> Result<i32> {
    let mut argv = vec![OsString::from("packages remove")];
    argv.extend_from_slice(args);
    let a = match RemoveArgs::try_parse_from(argv) {
        Ok(v) => v,
        Err(e) => {
            e.print()?;
            return Ok(if e.use_stderr() { 2 } else { 0 });
        }
    };
    let packages = discover(&crate::gates::harness_root())?;
    let parent = a.parent.as_deref().map(parse_parent).transpose()?;
    let targets: Vec<RemoveTarget> = match &a.name {
        None => Vec::new(),
        Some(name) => match resolve_set(&packages, name)? {
            Some(set) => {
                ensure!(parent.is_none(), "--parent applies to one package, not a set");
                set.into_iter()
                    .map(|p| RemoveTarget {
                        name: p.name.clone(),
                        parent: p.parent.clone(),
                        exact: true,
                    })
                    .collect()
            }
            // A `push --git` root carries a name this harness does not list.
            None => {
                let known = resolve(&packages, name).ok();
                vec![RemoveTarget {
                    name: known.map_or(name, |p| &p.name).clone(),
                    exact: parent.is_some(),
                    parent: parent
                        .or_else(|| known.map(|p| p.parent.clone()))
                        .unwrap_or_default(),
                }]
            }
        },
    };
    let mut transport = studio_transport(a.mcp_cmd.as_deref(), &a.studio_id)?;
    let result = match remove(&mut transport, &targets, a.all) {
        Ok(result) => result,
        Err(error) => {
            println!("packages-remove|FAILED|{error:#}");
            return Ok(2);
        }
    };
    let removed = result["removed"].as_array().map_or(&[][..], Vec::as_slice);
    for root in removed {
        println!(
            "packages-remove|REMOVED|{}|{}|scripts={}",
            root["name"].as_str().unwrap_or(""),
            root["path"].as_str().unwrap_or(""),
            root["scripts"]
        );
    }
    for name in result["missing"].as_array().into_iter().flatten() {
        println!("packages-remove|MISSING|{}", name.as_str().unwrap_or(""));
    }
    if removed.is_empty() {
        println!("packages-remove|NONE|no root carries the HarnessPackage attribute asked for");
        return Ok(2);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom_weak::types::Variant;

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn fixture() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        let r = temp.path();
        let p = "packages/ReplicatedStorage/Packages";
        write(r, &format!("{p}/Pkg/init.luau"), "return {}\r\n");
        write(r, &format!("{p}/Pkg/Child.luau"), "return 1\n");
        write(r, &format!("{p}/Pkg/Run.server.luau"), "print('s')\n");
        write(r, &format!("{p}/Pkg/View.client.lua"), "print('c')\n");
        write(r, &format!("{p}/Pkg/Sub/Deep.lua"), "return 2\n");
        write(r, &format!("{p}/Pkg/LICENSE.txt"), "license");
        write(r, &format!("{p}/Pkg/.DS_Store"), "x");
        write(
            r,
            &format!("{p}/Pkg/tree.model.json"),
            r#"{"className":"StringValue","children":[{"name":"leaf","className":"StringValue"}]}"#,
        );
        write(
            r,
            &format!("{p}/Pkg/Vend/default.project.json"),
            r#"{"name":"vend","tree":{"$path":"src"}}"#,
        );
        write(r, &format!("{p}/Pkg/Vend/src/init.lua"), "return 'v'\n");
        write(r, &format!("{p}/Pkg/Vend/LICENSE"), "l");
        write(r, &format!("{p}/Signal.luau"), "return {}\n");
        write(r, "packages/ServerStorage/Tool.luau", "return 3\n");
        write(
            r,
            "packages/ServerScriptService/Modules/Signal.luau",
            "return {}\n",
        );
        write(
            r,
            "packages/StarterPlayer/StarterPlayerScripts/Controllers/Gui/init.luau",
            "return {}\n",
        );
        write(r, "shared/test_support/Runner.luau", "return {}\n");
        temp
    }

    fn decode(built: &Built) -> WeakDom {
        rbx_binary::from_reader(built.rbxm.as_slice()).unwrap()
    }

    fn child<'a>(
        dom: &'a WeakDom,
        parent: rbx_dom_weak::types::Ref,
        name: &str,
    ) -> &'a rbx_dom_weak::Instance {
        dom.get_by_ref(parent)
            .unwrap()
            .children()
            .iter()
            .map(|r| dom.get_by_ref(*r).unwrap())
            .find(|i| i.name == name)
            .unwrap_or_else(|| panic!("missing child {name}"))
    }

    fn attr(inst: &rbx_dom_weak::Instance, key: &str) -> Option<String> {
        match inst.properties.get(&rbx_dom_weak::ustr("Attributes")) {
            Some(Variant::Attributes(a)) => match a.get(key) {
                Some(Variant::String(s)) => Some(s.clone()),
                // Attribute strings decode as BinaryString; Studio reads them as strings.
                Some(Variant::BinaryString(b)) => {
                    String::from_utf8(AsRef::<[u8]>::as_ref(b).to_vec()).ok()
                }
                _ => None,
            },
            _ => None,
        }
    }

    #[test]
    fn discovers_units_and_default_parents() {
        let temp = fixture();
        let found = discover(temp.path()).unwrap();
        let view: Vec<_> = found
            .iter()
            .map(|p| (p.name.as_str(), p.parent.join(".")))
            .collect();
        assert!(view.contains(&("Pkg", "ReplicatedStorage.Packages".into())));
        assert!(view.contains(&("Tool", "ServerStorage".into())));
        assert!(view.contains(&(
            "Gui",
            "StarterPlayer.StarterPlayerScripts.Controllers".into()
        )));
        assert!(view.contains(&("TestSupport", "ReplicatedStorage".into())));
        assert_eq!(resolve(&found, "Pkg").unwrap().name, "Pkg");
        assert!(
            resolve(&found, "Signal").is_err(),
            "two Signal units must be ambiguous"
        );
        let exact = resolve(&found, "ServerScriptService/Modules/Signal").unwrap();
        assert_eq!(exact.parent, ["ServerScriptService", "Modules"]);
        assert_eq!(
            resolve(&found, "packages/ReplicatedStorage/Packages/Signal.luau")
                .unwrap()
                .parent,
            ["ReplicatedStorage", "Packages"]
        );
        assert!(resolve(&found, "Nope").is_err());
    }

    #[test]
    fn builder_maps_classes_attributes_and_digests() {
        let temp = fixture();
        let found = discover(temp.path()).unwrap();
        let built = build(resolve(&found, "Pkg").unwrap(), "abc123").unwrap();
        let dom = decode(&built);
        let top = dom.get_by_ref(dom.root_ref()).unwrap().children()[0];
        let root = dom.get_by_ref(top).unwrap();
        assert_eq!(
            (root.name.as_str(), root.class.as_str()),
            ("Pkg", "ModuleScript")
        );
        assert_eq!(attr(root, "HarnessPackage").as_deref(), Some("Pkg"));
        assert_eq!(attr(root, "HarnessRevision").as_deref(), Some("abc123"));
        assert_eq!(attr(root, "HarnessDigest"), Some(digest(b"return {}\r\n")));
        assert_eq!(child(&dom, top, "Child").class, "ModuleScript");
        assert_eq!(child(&dom, top, "Run").class, "Script");
        assert_eq!(child(&dom, top, "View").class, "LocalScript");
        let sub = child(&dom, top, "Sub");
        assert_eq!(sub.class, "Folder");
        assert_eq!(child(&dom, sub.referent(), "Deep").class, "ModuleScript");
        let vend = child(&dom, top, "Vend");
        assert_eq!(
            vend.class, "ModuleScript",
            "default.project.json $path makes src the instance"
        );
        assert!(vend.children().is_empty());
        let tree = child(&dom, top, "tree");
        assert_eq!(tree.class, "StringValue");
        assert_eq!(child(&dom, tree.referent(), "leaf").class, "StringValue");
        assert_eq!(
            root.children().len(),
            6,
            "LICENSE.txt and dotfiles are not instances"
        );
        assert_eq!(
            built.skipped, 1,
            "only LICENSE.txt; Vend/LICENSE sits outside its project $path"
        );
        assert_eq!(built.folders, 1);
        let keys: Vec<_> = built.digests.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "Pkg",
                "Pkg/Child",
                "Pkg/Run",
                "Pkg/Sub/Deep",
                "Pkg/Vend",
                "Pkg/View"
            ]
        );
        let deep = child(&dom, sub.referent(), "Deep");
        assert_eq!(attr(deep, "HarnessDigest"), Some(digest(b"return 2\n")));
        assert_eq!(built.digests["Pkg/Sub/Deep"], digest(b"return 2\n"));
        match deep.properties.get(&rbx_dom_weak::ustr("Source")) {
            Some(Variant::String(s)) => assert_eq!(s, "return 2\n"),
            other => panic!("Source missing: {other:?}"),
        }
    }

    #[test]
    fn builder_handles_single_files_and_test_support() {
        let temp = fixture();
        let found = discover(temp.path()).unwrap();
        let tool = build(resolve(&found, "Tool").unwrap(), "r").unwrap();
        let dom = decode(&tool);
        let top = dom
            .get_by_ref(dom.get_by_ref(dom.root_ref()).unwrap().children()[0])
            .unwrap();
        assert_eq!(top.class, "ModuleScript");
        assert_eq!(attr(top, "HarnessPackage").as_deref(), Some("Tool"));
        assert_eq!(attr(top, "HarnessDigest"), Some(digest(b"return 3\n")));
        let support = build(resolve(&found, "TestSupport").unwrap(), "r").unwrap();
        let dom = decode(&support);
        let top = dom
            .get_by_ref(dom.get_by_ref(dom.root_ref()).unwrap().children()[0])
            .unwrap();
        assert_eq!(
            (top.name.as_str(), top.class.as_str()),
            ("TestSupport", "Folder")
        );
        assert_eq!(
            support.digests.keys().collect::<Vec<_>>(),
            ["TestSupport/Runner"]
        );
    }

    #[test]
    fn builder_refuses_duplicate_names_and_wide_projects() {
        let temp = tempfile::tempdir().unwrap();
        let r = temp.path();
        write(r, "packages/ReplicatedStorage/Packages/A/X.luau", "");
        write(r, "packages/ReplicatedStorage/Packages/A/X.lua", "");
        write(
            r,
            "packages/ReplicatedStorage/Packages/B/default.project.json",
            r#"{"tree":{"$path":"src","Extra":{}}}"#,
        );
        let found = discover(r).unwrap();
        assert!(build(resolve(&found, "A").unwrap(), "r").is_err());
        assert!(build(resolve(&found, "B").unwrap(), "r").is_err());
    }

    /// Every supplied harness package builds, and Jest `_Index` keeps its T5 shape.
    #[test]
    fn harness_packages_build() {
        let harness = crate::gates::harness_root();
        let found = discover(&harness).unwrap();
        for package in &found {
            build(package, "r").unwrap_or_else(|e| panic!("{}: {e:#}", package.rel));
        }
        if let Ok(index) = resolve(&found, "ReplicatedStorage/Packages/_Index") {
            let built = build(index, "r").unwrap();
            assert!(built.digests.len() > 500, "{} scripts", built.digests.len());
            assert!(built.digests.contains_key("_Index/roblox_jest@3.21.0/jest"));
        }
    }

    #[test]
    fn long_strings_avoid_their_close() {
        assert_eq!(long_string("a"), "[[a]]");
        assert_eq!(long_string("x]]y"), "[=[x]]y]=]");
        assert_eq!(long_string("]]]=]"), "[==[]]]=]]==]");
    }

    struct Fake {
        calls: Vec<String>,
        fail_at: Option<usize>,
        commit_reply: String,
    }

    impl Transport for Fake {
        fn execute(&mut self, code: &str) -> Result<String> {
            self.calls.push(code.to_string());
            let n = self.calls.len();
            if self.fail_at == Some(n) {
                bail!("studiomcp-timeout");
            }
            if code.contains("SerializationService") {
                return Ok(self.commit_reply.clone());
            }
            if code.contains("harness-transfer:cleared") {
                return Ok("harness-transfer:cleared".into());
            }
            let ack = Regex::new(r#"return "(harness-transfer:\d+/\d+)""#).unwrap();
            Ok(ack.captures(code).unwrap()[1].to_string())
        }
    }
    use regex::Regex;

    fn sample() -> Built {
        Built {
            rbxm: (0..=255u8).cycle().take(1000).collect(),
            digests: BTreeMap::from([
                ("Pkg".to_string(), digest(b"x")),
                ("Pkg/A".to_string(), digest(b"y")),
            ]),
            folders: 0,
            skipped: 0,
        }
    }

    fn request<'a>(parent: &'a [String]) -> PushRequest<'a> {
        PushRequest {
            id: "abc123",
            name: "Pkg",
            revision: "rev",
            parent,
            replace: false,
            chunk_limit: 300,
        }
    }

    #[test]
    fn push_sends_ordered_chunks_then_one_commit() {
        let built = sample();
        let parent = vec!["ReplicatedStorage".to_string(), "Packages".to_string()];
        let mut fake = Fake {
            calls: Vec::new(),
            fail_at: None,
            commit_reply: r#"{"status":"pushed","path":"ReplicatedStorage.Packages.Pkg","scripts":2,"folders":0,"replaced":false,"created":[]}"#.into(),
        };
        let result = push(&mut fake, &request(&parent), &built).unwrap();
        let encoded = base64::engine::general_purpose::STANDARD.encode(&built.rbxm);
        let count = encoded.len().div_ceil(300);
        assert_eq!(fake.calls.len(), count + 1);
        assert_eq!(result["chunks"], count);
        assert_eq!(result["scripts"], 2);
        let part = Regex::new(r#"Slot\.Parts\[(\d+)\] = "([A-Za-z0-9+/=]*)""#).unwrap();
        let mut joined = String::new();
        for (i, call) in fake.calls[..count].iter().enumerate() {
            let c = part.captures(call).unwrap();
            assert_eq!(c[1].parse::<usize>().unwrap(), i + 1);
            assert!(c[2].len() <= 300);
            assert!(call.contains("shared.__HarnessTransfer"));
            assert!(call.contains(&format!("Count = {count}")));
            joined.push_str(&c[2]);
        }
        assert_eq!(joined, encoded);
        let commit = fake.calls.last().unwrap();
        assert!(commit.contains("DeserializeInstancesAsync"));
        assert!(commit.contains(r#""id":"abc123""#));
        assert!(commit.contains(&format!(r#""chunks":{count}"#)));
        assert!(commit.contains(r#""bytes":1000"#));
        assert!(commit.contains(r#""parent":["ReplicatedStorage","Packages"]"#));
        assert!(commit.contains(&built.digests["Pkg/A"]));
        assert!(commit.contains(r#""replace":false"#));
        assert!(
            commit.contains("Slots[Spec.id] = nil"),
            "commit clears the slot"
        );
    }

    #[test]
    fn push_clears_slot_when_a_chunk_fails() {
        let built = sample();
        let parent = vec!["ReplicatedStorage".to_string()];
        let mut fake = Fake {
            calls: Vec::new(),
            fail_at: Some(2),
            commit_reply: String::new(),
        };
        let error = push(&mut fake, &request(&parent), &built).unwrap_err();
        assert!(format!("{error:#}").contains("slot cleared"));
        assert_eq!(fake.calls.len(), 3);
        assert!(fake.calls[2].contains("harness-transfer:cleared"));
        assert!(fake.calls[2].contains("abc123"));
    }

    #[test]
    fn push_reports_commit_refusals() {
        let built = sample();
        let parent = vec!["ReplicatedStorage".to_string()];
        let mut fake = Fake {
            calls: Vec::new(),
            fail_at: None,
            commit_reply: r#"{"status":"error","reason":"target-exists","detail":"pass --replace to swap it"}"#.into(),
        };
        let error = push(&mut fake, &request(&parent), &built).unwrap_err();
        assert!(error.to_string().contains("target-exists"));
        let mut lost = Fake {
            calls: Vec::new(),
            fail_at: Some(6),
            commit_reply: String::new(),
        };
        let error = push(&mut lost, &request(&parent), &built).unwrap_err();
        assert!(format!("{error:#}").contains("unknown outcome"));
        assert!(lost
            .calls
            .last()
            .unwrap()
            .contains("harness-transfer:cleared"));
    }

    #[test]
    fn parent_paths_accept_dots_and_json() {
        assert_eq!(
            parse_parent("game.ReplicatedStorage.Packages").unwrap(),
            ["ReplicatedStorage", "Packages"]
        );
        assert_eq!(parse_parent(r#"["A.B","C"]"#).unwrap(), ["A.B", "C"]);
        assert!(parse_parent("A..B").is_err());
    }

    /// Run the commit's decode, digest and escape helpers under Lute when it is bundled.
    #[test]
    fn luau_helpers_match_rust() {
        let lute = crate::gates::harness_root().join("tools/bin/lute");
        if !lute.is_file() {
            return;
        }
        let bytes: Vec<u8> = (0..=255u8).chain(*b"tail").collect();
        let source = "local x = 1\r\nreturn x\n\u{e9}";
        let mut script = String::from(LUAU_HELPERS);
        script.push_str("local function Hex(b) local t = {} for i = 0, buffer.len(b) - 1 do t[#t+1] = string.format('%02x', buffer.readu8(b, i)) end return table.concat(t) end\n");
        for len in [0usize, 1, 2, 3, 4, 260] {
            let slice = &bytes[..len];
            let encoded = base64::engine::general_purpose::STANDARD.encode(slice);
            script.push_str(&format!(
                "do local b = DecodeBase64(\"{encoded}\") assert(b and Hex(b) == \"{}\", \"bytes {len}\") end\n",
                hex::encode(slice)
            ));
        }
        script.push_str("assert(DecodeBase64(\"ab$=\") == nil, \"alphabet\")\n");
        script.push_str(&format!(
            "assert(Digest({}) == \"{}\", \"digest\")\n",
            long_string(source),
            digest(source.as_bytes())
        ));
        script.push_str(&format!(
            "assert(Escape(\"a/b%c|d\\n\") == \"{}\", \"escape\")\nprint(\"helpers-ok\")\n",
            escape_segment("a/b%c|d\n")
        ));
        // The full commit call must compile; wrapping it in an uncalled function skips `game`.
        let parent = vec!["ReplicatedStorage".to_string()];
        let commit = commit_code(&request(&parent), &sample(), 1).unwrap();
        script = format!("local function _Commit()\n{commit}\nend\n{script}");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("helpers.luau");
        fs::write(&file, script).unwrap();
        let out = Command::new(&lute).arg("run").arg(&file).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(text.contains("helpers-ok"), "{text}");
    }
}
