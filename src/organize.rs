//! `harness studio organize`: builds one place's Studio layout from `manifest.json` in an open,
//! cloud-saved Studio whose PlaceId matches the AGENTS.md `## places` block. One read-only probe,
//! one batch commit (folders, entry scripts, frames, harness attributes), then the selected
//! harness assets through the in-memory transfer. Reruns change nothing.
use crate::studio_link::{
    AttributeValue, BatchEntry, BatchResult, BatchStatus, Create, InstanceProbe, SetAttribute,
    StudioRpc, FOLDER_CLASS,
};
use crate::studio_write::escape_segment;
use crate::transfer::{self, Package, Transport};
use anyhow::{anyhow, bail, ensure, Result};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    path::Path,
};

pub const MANAGED: &str = "HarnessManaged";
pub const PLACE: &str = "HarnessPlace";

/// Shared containers; they become Roblox Packages, so they carry no place attribute.
pub const SHARED_FOLDERS: &[&str] = &[
    "ReplicatedStorage/Packages",
    "ReplicatedStorage/Modules",
    "ReplicatedStorage/Types",
    "ServerScriptService/Services",
    "ServerScriptService/Modules",
    "StarterPlayer/StarterPlayerScripts/Controllers",
];
/// Place-specific folders, stamped with `HarnessPlace`. Parents precede children.
pub const PLACE_FOLDERS: &[&str] = &[
    "ServerScriptService/PlaceServices",
    "ServerScriptService/Tests",
    "StarterPlayer/StarterPlayerScripts/PlaceControllers",
    "StarterPlayer/StarterPlayerScripts/PlaceChildren",
    "StarterPlayer/StarterPlayerScripts/PlaceChildren/Effects",
    "StarterPlayer/StarterPlayerScripts/PlaceChildren/Gui",
    "StarterPlayer/StarterPlayerScripts/PlaceChildren/Updates",
    "StarterPlayer/StarterPlayerScripts/Tests",
];
pub const SERVER_ENTRY: &str = "ServerScriptService/Server";
pub const CLIENT_ENTRY: &str = "StarterPlayer/StarterPlayerScripts/Client";
pub const SERVER_TESTS: &str = "ServerScriptService/Tests";
pub const CLIENT_TESTS: &str = "StarterPlayer/StarterPlayerScripts/Tests";

/// One harness-managed instance of a place's layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub path: String,
    pub class_name: &'static str,
    /// Place-specific nodes carry `HarnessPlace`.
    pub place_specific: bool,
    /// Entry script text; `None` for folders.
    pub text: Option<String>,
}

/// A confirmed service or controller frame for this place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub path: String,
    pub text: String,
}

/// Everything organize keeps in a place, in parent-first order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub nodes: Vec<Node>,
    pub frames: Vec<Frame>,
}

pub(crate) fn manifest_places(manifest: &Value) -> Result<Vec<String>> {
    let places: Vec<String> = match &manifest["places"] {
        Value::Array(items) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or_else(|| anyhow!("manifest places must be names"))
            })
            .collect::<Result<_>>()?,
        Value::String(text) => crate::scaffold::parse_places(text)?,
        _ => bail!("manifest has no places"),
    };
    ensure!(!places.is_empty(), "manifest has no places");
    Ok(places)
}

/// The manifest's selected harness assets.
pub fn manifest_assets(manifest: &Value) -> Vec<String> {
    match &manifest["assets"] {
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Value::String(text) => text
            .split([',', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "none")
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// The layout of `place` from a schema-1 manifest.
pub fn layout(manifest: &Value, place: &str) -> Result<Layout> {
    ensure!(manifest["schema"] == 1, "manifest: schema 1 is required");
    let places = manifest_places(manifest)?;
    ensure!(
        places.iter().any(|p| p == place),
        "place {place} is not in manifest.json places ({})",
        places.join(", ")
    );
    let mut nodes = Vec::new();
    for path in SHARED_FOLDERS {
        nodes.push(Node {
            path: path.to_string(),
            class_name: FOLDER_CLASS,
            place_specific: false,
            text: None,
        });
    }
    for path in PLACE_FOLDERS {
        nodes.push(Node {
            path: path.to_string(),
            class_name: FOLDER_CLASS,
            place_specific: true,
            text: None,
        });
    }
    nodes.push(Node {
        path: SERVER_ENTRY.into(),
        class_name: "Script",
        place_specific: false,
        text: Some(crate::scaffold::template("SERVER_ENTRY")),
    });
    nodes.push(Node {
        path: CLIENT_ENTRY.into(),
        class_name: "LocalScript",
        place_specific: false,
        text: Some(crate::scaffold::template("CLIENT_ENTRY")),
    });
    let mut frames = Vec::new();
    for (field, shared, local, template) in [
        (
            "services",
            "ServerScriptService/Services",
            "ServerScriptService/PlaceServices",
            "SERVICE_FRAME",
        ),
        (
            "controllers",
            "StarterPlayer/StarterPlayerScripts/Controllers",
            "StarterPlayer/StarterPlayerScripts/PlaceControllers",
            "CONTROLLER_FRAME",
        ),
    ] {
        let text = manifest[field].as_str().unwrap_or("none");
        for (scope, name) in crate::scaffold::parse_components(text, &places)? {
            let parent = if scope == "shared" {
                shared
            } else if scope == place {
                local
            } else {
                continue;
            };
            frames.push(Frame {
                path: format!("{parent}/{}", escape_segment(&name)),
                text: crate::scaffold::template(template),
            });
        }
    }
    Ok(Layout { nodes, frames })
}

/// Harness packages an asset choice selects, by their default parent.
pub fn selected_packages(packages: &[Package], assets: &[String]) -> Vec<Package> {
    let parents: BTreeSet<&str> = assets
        .iter()
        .flat_map(|asset| match asset.as_str() {
            "packages" => vec!["ReplicatedStorage/Packages", "ServerScriptService/Modules"],
            "services" => vec!["ReplicatedStorage/Types", "ServerScriptService/Services"],
            "controllers" => vec!["StarterPlayer/StarterPlayerScripts/Controllers"],
            _ => vec![],
        })
        .collect();
    packages
        .iter()
        .filter(|p| parents.contains(p.parent.join("/").as_str()) && !p.name.ends_with(".spec"))
        .cloned()
        .collect()
}

/// A package's escaped instance path at its default parent.
pub fn package_path(package: &Package) -> String {
    package
        .parent
        .iter()
        .chain(std::iter::once(&package.name))
        .map(|s| escape_segment(s))
        .collect::<Vec<_>>()
        .join("/")
}

/// What one organize run changes.
pub struct Plan {
    pub batch: Vec<BatchEntry>,
    pub attributes: Vec<SetAttribute>,
    pub pushes: Vec<Package>,
    pub refusals: Vec<String>,
}

fn managed_attributes(node: &Node, place: &str) -> Vec<(&'static str, AttributeValue)> {
    let mut out = vec![(MANAGED, AttributeValue::Bool(true))];
    if node.place_specific {
        out.push((PLACE, AttributeValue::String(place.to_string())));
    }
    out
}

fn attribute_matches(probe: &InstanceProbe, name: &str, value: &AttributeValue) -> bool {
    match (probe.attributes.get(name), value) {
        (Some(Value::Bool(a)), AttributeValue::Bool(b)) => a == b,
        (Some(Value::String(a)), AttributeValue::String(b)) => a == b,
        (Some(Value::Number(a)), AttributeValue::Number(b)) => a.as_f64() == Some(*b),
        _ => false,
    }
}

/// Every path organize probes for `layout` and `packages`.
pub fn probe_paths(layout: &Layout, packages: &[Package]) -> Vec<String> {
    layout
        .nodes
        .iter()
        .map(|n| n.path.clone())
        .chain(layout.frames.iter().map(|f| f.path.clone()))
        .chain(packages.iter().map(package_path))
        .collect()
}

/// Plans the changes that bring the probed place to `layout`. Present instances keep their
/// text; only missing ones are created and only absent or different attributes are set.
pub fn plan(
    layout: &Layout,
    place: &str,
    probes: &BTreeMap<String, InstanceProbe>,
    packages: &[Package],
) -> Plan {
    let mut out = Plan {
        batch: Vec::new(),
        attributes: Vec::new(),
        pushes: Vec::new(),
        refusals: Vec::new(),
    };
    let missing = |path: &str| probes.get(path).is_none_or(|p| p.status == "missing");
    for node in &layout.nodes {
        let probe = probes.get(&node.path);
        match probe {
            Some(p) if p.status == "ambiguous" => out
                .refusals
                .push(format!("{}: several instances share this path", node.path)),
            Some(p) if p.present() && p.class_name.as_deref() != Some(node.class_name) => {
                out.refusals.push(format!(
                    "{}: is a {}, expected a {}",
                    node.path,
                    p.class_name.as_deref().unwrap_or("?"),
                    node.class_name
                ))
            }
            _ => {}
        }
        if missing(&node.path) {
            let (parent, _) = node.path.rsplit_once('/').unwrap_or_default();
            out.batch.push(BatchEntry {
                instance_path: node.path.clone(),
                expected_digest: None,
                new_text: node.text.clone().unwrap_or_default(),
                create: Some(Create {
                    class_name: node.class_name.into(),
                    parent: parent.into(),
                }),
            });
        }
        for (name, value) in managed_attributes(node, place) {
            if probe.is_some_and(|p| p.present() && attribute_matches(p, name, &value)) {
                continue;
            }
            out.attributes.push(SetAttribute {
                instance_path: node.path.clone(),
                name: name.into(),
                value,
            });
        }
    }
    let provided: BTreeSet<String> = packages.iter().map(package_path).collect();
    for frame in &layout.frames {
        if provided.contains(&frame.path) || !missing(&frame.path) {
            continue;
        }
        let (parent, _) = frame.path.rsplit_once('/').unwrap_or_default();
        out.batch.push(BatchEntry {
            instance_path: frame.path.clone(),
            expected_digest: None,
            new_text: frame.text.clone(),
            create: Some(Create {
                class_name: "ModuleScript".into(),
                parent: parent.into(),
            }),
        });
    }
    for package in packages {
        if missing(&package_path(package)) {
            out.pushes.push(package.clone());
        }
    }
    out
}

/// Findings for `check project`: each node of `layout` must exist with its class and carry
/// `HarnessManaged=true`, and place-specific nodes `HarnessPlace=<place>`.
pub fn tree_findings(
    layout: &Layout,
    place: &str,
    probes: &BTreeMap<String, InstanceProbe>,
) -> Vec<String> {
    let mut out = Vec::new();
    for node in &layout.nodes {
        let Some(probe) = probes.get(&node.path).filter(|p| p.present()) else {
            out.push(format!(
                "studio {place}: {} is absent; run `harness studio organize --place {place}`",
                node.path
            ));
            continue;
        };
        if probe.class_name.as_deref() != Some(node.class_name) {
            out.push(format!(
                "studio {place}: {} is a {}, expected a {}",
                node.path,
                probe.class_name.as_deref().unwrap_or("?"),
                node.class_name
            ));
        }
        for (name, value) in managed_attributes(node, place) {
            if !attribute_matches(probe, name, &value) {
                out.push(format!(
                    "studio {place}: {} lacks {name}={}",
                    node.path,
                    match &value {
                        AttributeValue::Bool(b) => b.to_string(),
                        AttributeValue::String(s) => s.clone(),
                        AttributeValue::Number(n) => n.to_string(),
                    }
                ));
            }
        }
    }
    out
}

/// The PlaceId recorded for `place` in the AGENTS.md `## places` block.
pub fn mapped_place_id(root: &Path, place: &str) -> Result<u64> {
    let mapping = crate::studio::read_places_block(&root.join("AGENTS.md"))?;
    mapping.get(place).copied().ok_or_else(|| {
        anyhow!(
            "place-unmapped: {place} has no PlaceId in the AGENTS.md `## places` block; open it in Studio and record it with `harness studio map {place}`"
        )
    })
}

/// Picks the Studio for `expected` PlaceId (or checks the named one) and refuses local files,
/// unsaved places, playtests and other places.
pub fn select_studio(
    rpc: &mut StudioRpc,
    expected: u64,
    studio_id: Option<&str>,
) -> Result<String> {
    let studios = rpc.list_studios()?;
    let entry = match studio_id {
        Some(id) => studios
            .iter()
            .find(|s| s["id"] == id)
            .ok_or_else(|| anyhow!("no-studio: {id} is not in the Studio list"))?,
        None => {
            let found: Vec<&Value> = studios
                .iter()
                .filter(|s| s["place_id"].as_u64() == Some(expected))
                .collect();
            match found.as_slice() {
                [one] => *one,
                [] => bail!(
                    "no-studio: open the cloud-saved place {expected} in Roblox Studio with MCP enabled, then retry"
                ),
                _ => bail!(
                    "ambiguous-studio: several Studios have place {expected} open; pass --studio-id"
                ),
            }
        }
    };
    check_studio_entry(entry, expected)?;
    Ok(entry["id"].as_str().unwrap_or_default().to_string())
}

/// Refuses a Studio list entry that is a local file, not cloud-saved, playing or another place.
pub fn check_studio_entry(entry: &Value, expected: u64) -> Result<()> {
    crate::studio_link::check_writable(entry)?;
    if entry["mode"] == "Play" {
        bail!("studio-playing: stop the playtest; organize needs stopped Edit")
    }
    if let Some(found) = entry["place_id"].as_u64() {
        ensure!(
            found == expected,
            "wrong-place: the Studio has place {found} open, but AGENTS.md maps {expected}"
        );
    }
    Ok(())
}

/// Probes `paths` and refuses a place whose PlaceId differs from `expected`.
pub fn probe(
    rpc: &mut StudioRpc,
    paths: &[String],
    expected: u64,
) -> Result<BTreeMap<String, InstanceProbe>> {
    let result = rpc.probe_instances(paths)?;
    ensure!(
        result.place_id == expected,
        "wrong-place: the Studio has place {} open, but AGENTS.md maps {expected}",
        result.place_id
    );
    Ok(result
        .entries
        .into_iter()
        .map(|e| (e.instance_path.clone(), e))
        .collect())
}

/// Commits a batch and attribute sets in one call; anything but `Committed` is an error that
/// names each state.
pub fn commit(
    rpc: &mut StudioRpc,
    batch: &[BatchEntry],
    attributes: &[SetAttribute],
) -> Result<BatchResult> {
    let result = rpc.apply_batch_with_attributes(batch, attributes)?;
    if result.status == BatchStatus::Committed {
        return Ok(result);
    }
    let states: Vec<String> = result
        .entries
        .iter()
        .map(|e| format!("{}={}", e.instance_path, e.status))
        .collect();
    bail!(
        "studio-write-{:?}: {} [{}]",
        result.status,
        result.reason.as_deref().unwrap_or("no reason"),
        states.join(", ")
    )
}

/// `transfer::Transport` over a connected `StudioRpc`, targeting stopped Edit.
pub struct RpcTransport<'a> {
    pub rpc: &'a mut StudioRpc,
    pub studio_id: String,
}

impl Transport for RpcTransport<'_> {
    fn execute(&mut self, code: &str) -> Result<String> {
        self.rpc.execute_write(code, &self.studio_id)
    }
}

/// Builds `package` in memory and pushes it under `parent` without replacing anything.
pub fn push_package(
    transport: &mut dyn Transport,
    package: &Package,
    parent: &[String],
    revision: &str,
) -> Result<Value> {
    let built = transfer::build(package, revision)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    transfer::push(
        transport,
        &transfer::PushRequest {
            id: &id[..16],
            name: &package.name,
            revision,
            parent,
            replace: false,
            chunk_limit: transfer::CHUNK_LIMIT,
        },
        &built,
    )
}

fn read_manifest(root: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(root.join("manifest.json"))
        .map_err(|e| anyhow!("manifest: cannot read manifest.json: {e}"))?;
    let manifest: Value = serde_json::from_str(&text)?;
    ensure!(manifest.is_object(), "manifest: an object is required");
    Ok(manifest)
}

const HELP: &str = "Usage: harness [--root PROJECT] studio organize --place <Name> [--studio-id <id>]

Builds the place's Studio layout from manifest.json in one commit: shared and place folders,
the Server and Client entry scripts, confirmed service and controller frames, and HarnessManaged
and HarnessPlace attributes. Then pushes the selected harness assets. The open Studio must be
a cloud-saved place whose PlaceId matches the AGENTS.md `## places` block. Reruns are no-ops.";

/// `harness studio organize`.
pub fn run(args: &[OsString]) -> Result<i32> {
    let mut place = None;
    let mut studio_id = None;
    let mut mcp_cmd = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .map(|v| v.to_string_lossy().into_owned())
                .ok_or_else(|| anyhow!("{name} requires a value"))
        };
        match arg.to_str().unwrap_or("") {
            "--place" => place = Some(value("--place")?),
            "--studio-id" => studio_id = Some(value("--studio-id")?),
            "--mcp-cmd" => mcp_cmd = Some(value("--mcp-cmd")?),
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(0);
            }
            other => {
                eprintln!("unrecognized argument: {other}\n\n{HELP}");
                return Ok(2);
            }
        }
    }
    let Some(place) = place else {
        eprintln!("--place is required\n\n{HELP}");
        return Ok(2);
    };
    let root = std::env::current_dir()?;
    match organize(&root, &place, studio_id.as_deref(), mcp_cmd.as_deref()) {
        Ok(code) => Ok(code),
        Err(error) => {
            println!("organize|{place}|REFUSED|{error:#}");
            Ok(2)
        }
    }
}

fn organize(
    root: &Path,
    place: &str,
    studio_id: Option<&str>,
    mcp_cmd: Option<&str>,
) -> Result<i32> {
    let manifest = read_manifest(root)?;
    let layout = layout(&manifest, place)?;
    let expected = mapped_place_id(root, place)?;
    let harness = crate::gates::harness_root();
    let packages = selected_packages(&transfer::discover(&harness)?, &manifest_assets(&manifest));
    let mut rpc = StudioRpc::new(mcp_cmd, 120)?;
    let studio = select_studio(&mut rpc, expected, studio_id)?;
    rpc.set_target(&studio);
    rpc.set_datamodel("Edit");
    let probes = probe(&mut rpc, &probe_paths(&layout, &packages), expected)?;
    let plan = plan(&layout, place, &probes, &packages);
    if !plan.refusals.is_empty() {
        bail!("nothing was written: {}", plan.refusals.join("; "))
    }
    let folders = plan
        .batch
        .iter()
        .filter(|e| e.create.as_ref().is_some_and(|c| c.class_name == FOLDER_CLASS))
        .count();
    let scripts = plan.batch.len() - folders;
    if plan.batch.is_empty() && plan.attributes.is_empty() {
        println!("organize|{place}|CURRENT|studio={studio}|place_id={expected}");
    } else {
        commit(&mut rpc, &plan.batch, &plan.attributes)?;
        println!(
            "organize|{place}|COMMITTED|studio={studio}|place_id={expected}|folders={folders}|scripts={scripts}|attributes={}",
            plan.attributes.len()
        );
    }
    let mut failed = 0;
    if !plan.pushes.is_empty() {
        let revision = transfer::revision(&harness);
        let mut transport = RpcTransport {
            rpc: &mut rpc,
            studio_id: studio.clone(),
        };
        for package in &plan.pushes {
            match push_package(&mut transport, package, &package.parent, &revision) {
                Ok(result) => println!(
                    "packages-push|PUSHED|{}|{}|scripts={}",
                    package.name,
                    result["path"].as_str().unwrap_or(""),
                    result["scripts"]
                ),
                Err(error) => {
                    failed += 1;
                    println!(
                        "packages-push|FAILED|{}|{}|{error:#}",
                        package.name,
                        package.parent.join(".")
                    );
                }
            }
        }
    }
    println!(
        "organize|{place}|ASSETS|pushed={}|present={}|failed={failed}",
        plan.pushes.len() - failed,
        packages.len() - plan.pushes.len()
    );
    Ok(if failed == 0 { 0 } else { 2 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest() -> Value {
        json!({"schema": 1, "places": ["Lobby", "Match"], "services": "shared: Combat; Match: Round",
               "controllers": "shared: Camera; Match: Movement", "assets": [], "harness": true})
    }

    fn present(class: &str, attributes: Value) -> InstanceProbe {
        InstanceProbe {
            instance_path: String::new(),
            status: "present".into(),
            class_name: Some(class.into()),
            attributes: attributes
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        }
    }

    #[test]
    fn layout_places_frames_by_scope() {
        let lobby = layout(&manifest(), "Lobby").unwrap();
        let frames: Vec<_> = lobby.frames.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            frames,
            [
                "ServerScriptService/Services/Combat",
                "StarterPlayer/StarterPlayerScripts/Controllers/Camera"
            ]
        );
        let matched = layout(&manifest(), "Match").unwrap();
        assert!(matched
            .frames
            .iter()
            .any(|f| f.path == "ServerScriptService/PlaceServices/Round"));
        assert!(layout(&manifest(), "Arena").is_err());
    }

    #[test]
    fn plan_creates_missing_and_then_is_empty() {
        let layout = layout(&manifest(), "Lobby").unwrap();
        let first = plan(&layout, "Lobby", &BTreeMap::new(), &[]);
        assert!(first.refusals.is_empty());
        assert_eq!(first.batch.len(), layout.nodes.len() + layout.frames.len());
        let mut probes = BTreeMap::new();
        for node in &layout.nodes {
            let mut attrs = json!({"HarnessManaged": true});
            if node.place_specific {
                attrs["HarnessPlace"] = json!("Lobby");
            }
            probes.insert(node.path.clone(), present(node.class_name, attrs));
        }
        for frame in &layout.frames {
            probes.insert(frame.path.clone(), present("ModuleScript", json!({})));
        }
        let again = plan(&layout, "Lobby", &probes, &[]);
        assert!(again.batch.is_empty() && again.attributes.is_empty());
        assert!(tree_findings(&layout, "Lobby", &probes).is_empty());
        probes.insert(
            SERVER_ENTRY.into(),
            present("ModuleScript", json!({"HarnessManaged": true})),
        );
        assert_eq!(plan(&layout, "Lobby", &probes, &[]).refusals.len(), 1);
        assert_eq!(tree_findings(&layout, "Match", &probes).len(), 9);
    }

    #[test]
    fn studio_entries_refuse_local_files_and_other_places() {
        let good = json!({"id": "1", "mode": "Edit", "place_id": 7, "persisted_to_cloud": true});
        assert!(check_studio_entry(&good, 7).is_ok());
        assert!(check_studio_entry(&good, 8).is_err());
        let local = json!({"id": "1", "mode": "Edit", "file": "/tmp/a.rbxl"});
        assert!(check_studio_entry(&local, 7)
            .unwrap_err()
            .to_string()
            .starts_with("local-place"));
    }
}
