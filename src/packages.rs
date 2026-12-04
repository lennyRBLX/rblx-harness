//! `harness packages record|status`: the shared containers P1–P8 of a Studio-layout game are
//! Roblox Packages. `record` stores each root's `PackageId`, `VersionNumber` and content digest in
//! `manifest.json` `packages`; `status` and `check project` compare every open mapped place with
//! it. One read-only `execute_luau` probe per place; no script text leaves Studio. The harness
//! never publishes, never writes `AutoUpdate` or `Status` and never moves a `PackageLink`: those
//! steps are printed for the developer.
use crate::organize::{self, CLIENT_ENTRY, SERVER_ENTRY, SHARED_FOLDERS};
use crate::studio_link::{PackageRoot, StudioRpc};
use crate::studio_write::escape_segment;
use anyhow::{anyhow, bail, ensure, Result};
use serde_json::{json, Map, Value};
use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

/// Folder names that hold place-specific code; any of them under a package root is place code.
pub const PLACE_CODE_NAMES: &[&str] = &["PlaceServices", "PlaceControllers", "PlaceChildren"];
const SERVICES: &str = "ServerScriptService/Services";
const CONTROLLERS: &str = "StarterPlayer/StarterPlayerScripts/Controllers";

/// Escaped instance paths of the package roots P1–P8, in table order.
pub fn roots() -> Vec<String> {
    SHARED_FOLDERS
        .iter()
        .copied()
        .chain([SERVER_ENTRY, CLIENT_ENTRY])
        .map(str::to_string)
        .collect()
}

/// The manifest key of a root: its instance path joined with dots.
pub fn dotted(path: &str) -> String {
    path.replace('/', ".")
}

/// One recorded package version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub id: u64,
    pub version: u64,
    pub digest: String,
}

/// The manifest's `packages` records by dotted root. An absent field is empty.
pub fn recorded(manifest: &Value) -> Result<BTreeMap<String, Record>> {
    let mut out = BTreeMap::new();
    match &manifest["packages"] {
        Value::Null => {}
        Value::Object(map) => {
            for (root, entry) in map {
                let id = entry["id"].as_u64().filter(|id| *id > 0);
                let version = entry["version"].as_u64();
                let digest = entry["digest"]
                    .as_str()
                    .filter(|d| crate::source_digest::valid_digest(d));
                let (Some(id), Some(version), Some(digest)) = (id, version, digest) else {
                    bail!("manifest packages: {root} needs a positive id, a version and a digest")
                };
                out.insert(
                    root.clone(),
                    Record {
                        id,
                        version,
                        digest: digest.to_string(),
                    },
                );
            }
        }
        _ => bail!("manifest packages: an object is required"),
    }
    Ok(out)
}

/// Names that mark place code: folder names anywhere under a root, and the manifest's
/// place-scoped service and controller names as direct children of P4 and P6 (names that are
/// also shared are skipped).
pub fn place_hints(manifest: &Value) -> (Vec<String>, BTreeMap<String, Vec<String>>) {
    let names = PLACE_CODE_NAMES.iter().map(|s| s.to_string()).collect();
    let mut children = BTreeMap::new();
    let Ok(places) = organize::manifest_places(manifest) else {
        return (names, children);
    };
    for (field, root) in [("services", SERVICES), ("controllers", CONTROLLERS)] {
        let text = manifest[field].as_str().unwrap_or("none");
        let Ok(components) = crate::scaffold::parse_components(text, &places) else {
            continue;
        };
        let shared: Vec<&str> = components
            .iter()
            .filter(|(scope, _)| scope == "shared")
            .map(|(_, name)| name.as_str())
            .collect();
        let mut local: Vec<String> = components
            .iter()
            .filter(|(scope, name)| scope != "shared" && !shared.contains(&name.as_str()))
            .map(|(_, name)| escape_segment(name))
            .collect();
        local.sort();
        local.dedup();
        if !local.is_empty() {
            children.insert(root.to_string(), local);
        }
    }
    (names, children)
}

/// One root's state in one place. `states` is `current` alone, or `missing`, or `foreign`, or
/// any of `behind`/`ahead`/`changed` plus `place-code-in-package`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootReport {
    pub root: String,
    pub states: Vec<&'static str>,
    pub id: Option<u64>,
    pub version: Option<u64>,
    pub digest: Option<String>,
    pub details: Vec<String>,
    /// Steps only the developer can take in Studio.
    pub steps: Vec<String>,
}

impl RootReport {
    pub fn current(&self) -> bool {
        self.states == ["current"]
    }

    /// States `check project` refuses: the place would not receive or would corrupt the shared
    /// package.
    pub fn blocking(&self) -> bool {
        self.states.iter().any(|s| {
            matches!(
                *s,
                "missing" | "behind" | "foreign" | "place-code-in-package"
            )
        })
    }
}

fn convert_step(root: &str, place: &str) -> String {
    format!(
        "In Studio, right-click {root} → Convert to Package, choose the universe owner (the group for team games; ownership cannot change later), enable AutoUpdate on its PackageLink, then run `harness packages record --place {place}`"
    )
}

fn insert_step(root: &str, record: &Record, unlinked: bool) -> String {
    let (parent, name) = root.rsplit_once('.').unwrap_or(("game", root));
    let clear = if unlinked {
        format!("delete the unlinked {root}, then ")
    } else {
        String::new()
    };
    format!(
        "In Studio, {clear}insert package {} from the Toolbox (My Packages or Group Packages) into {parent} as {name}, enable AutoUpdate on its PackageLink, then rerun `harness packages status`",
        record.id
    )
}

/// The state of one probed root against its record.
pub fn evaluate(place: &str, probe: &PackageRoot, record: Option<&Record>) -> RootReport {
    let root = dotted(&probe.path);
    let mut report = RootReport {
        root: root.clone(),
        states: Vec::new(),
        id: probe.link.as_ref().and_then(|l| l.package_id),
        version: probe.link.as_ref().and_then(|l| l.version),
        digest: probe.digest.clone(),
        details: Vec::new(),
        steps: Vec::new(),
    };
    let missing_step = |unlinked: bool| match record {
        Some(r) => insert_step(&root, r, unlinked),
        None => convert_step(&root, place),
    };
    if probe.status != "present" {
        report.states.push("missing");
        if probe.status == "ambiguous" {
            report
                .details
                .push("several instances share this path".into());
            report
                .steps
                .push(format!("Rename or remove the duplicate {root}"));
        } else {
            report.details.push("the root is absent".into());
            report.steps.push(format!(
                "Run `harness studio organize --place {place}` or insert the package"
            ));
            report.steps.push(missing_step(false));
        }
        return report;
    }
    let Some(link) = &probe.link else {
        report.states.push("missing");
        report.details.push("no PackageLink at the root".into());
        report.steps.push(missing_step(true));
        return report;
    };
    let Some(id) = link.package_id else {
        report.states.push("foreign");
        report.details.push(format!(
            "PackageId {} has no asset number",
            link.raw_id.as_deref().unwrap_or("(unreadable)")
        ));
        return report;
    };
    let Some(record) = record else {
        report.states.push("foreign");
        report
            .details
            .push(format!("PackageId {id} is not recorded in manifest.json"));
        report.steps.push(format!(
            "If package {id} is this game's shared {root}, run `harness packages record --place {place}`"
        ));
        return report;
    };
    if record.id != id {
        report.states.push("foreign");
        report.details.push(format!(
            "PackageId {id}, but manifest.json records {}",
            record.id
        ));
        report.steps.push(format!(
            "Replace the copy with package {} from the Toolbox and enable AutoUpdate, or run `harness packages record --place {place} --replace-id` if {id} is the new shared package",
            record.id
        ));
        return report;
    }
    match link.version {
        None => {
            report.states.push("behind");
            report.details.push("VersionNumber is unreadable".into());
        }
        Some(v) if v < record.version => {
            report.states.push("behind");
            report.details.push(format!(
                "version {v}, manifest.json records {}",
                record.version
            ));
            report.steps.push(format!(
                "Reopen {place} in Studio so AutoUpdate applies (only an unmodified copy updates), or right-click the package → Update All; then publish {place}"
            ));
        }
        Some(v) if v > record.version => {
            report.states.push("ahead");
            report.details.push(format!(
                "version {v}, manifest.json records {}",
                record.version
            ));
            report.steps.push(format!(
                "Run `harness packages record --place {place}` to store the published version"
            ));
        }
        Some(_) => {
            if probe.digest.as_deref() != Some(record.digest.as_str()) {
                report.states.push("changed");
                report.details.push(format!(
                    "content digest {} differs from the published {}",
                    probe.digest.as_deref().unwrap_or("(none)"),
                    record.digest
                ));
                report.steps.push(format!(
                    "When checks pass, right-click {root} → Publish to Package, then run `harness packages record --place {place}`; or revert the copy to version {}",
                    record.version
                ));
            }
        }
    }
    if probe.place_code_count > 0 {
        report.states.push("place-code-in-package");
        let more = probe.place_code_count as usize
            - probe.place_code.len().min(probe.place_code_count as usize);
        let mut list = probe.place_code.join(", ");
        if more > 0 {
            list.push_str(&format!(" and {more} more"));
        }
        report
            .details
            .push(format!("place-specific code under the root: {list}"));
        report.steps.push(format!(
            "Move {list} out of {root} into PlaceServices, PlaceControllers or PlaceChildren; put per-place settings in root attributes"
        ));
    }
    if report.states.is_empty() {
        report.states.push("current");
    }
    report
}

/// Probes the package roots of the open `place` (PlaceId `expected`) in one call and evaluates
/// each against the manifest.
pub fn check_place(
    rpc: &mut StudioRpc,
    manifest: &Value,
    place: &str,
    expected: u64,
) -> Result<Vec<RootReport>> {
    let records = recorded(manifest)?;
    let (names, children) = place_hints(manifest);
    let probe = rpc.probe_packages(&roots(), &names, &children)?;
    ensure!(
        probe.place_id == expected,
        "wrong-place: the Studio has place {} open, but AGENTS.md maps {expected}",
        probe.place_id
    );
    Ok(probe
        .roots
        .iter()
        .map(|r| evaluate(place, r, records.get(&dotted(&r.path))))
        .collect())
}

fn read_manifest(root: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(root.join("manifest.json"))
        .map_err(|e| anyhow!("manifest: cannot read manifest.json: {e}"))?;
    let manifest: Value = serde_json::from_str(&text)?;
    ensure!(manifest.is_object(), "manifest: an object is required");
    ensure!(manifest["schema"] == 1, "manifest: schema 1 is required");
    Ok(manifest)
}

fn write_manifest(root: &Path, manifest: &Value) -> Result<()> {
    let path = root.join("manifest.json");
    let tmp = root.join(".manifest.json.harness-tmp");
    std::fs::write(
        &tmp,
        format!("{}\n", serde_json::to_string_pretty(manifest)?),
    )?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

fn connect(
    root: &Path,
    place: &str,
    studio_id: Option<&str>,
    mcp_cmd: Option<&str>,
) -> Result<(StudioRpc, u64)> {
    let expected = organize::mapped_place_id(root, place)?;
    let mut rpc = StudioRpc::new(mcp_cmd, 60)?;
    let studio = organize::select_studio(&mut rpc, expected, studio_id)?;
    rpc.set_target(&studio);
    rpc.set_datamodel("Edit");
    Ok((rpc, expected))
}

/// One root's outcome in `record`.
#[derive(Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    Recorded(Record),
    Unchanged,
    Missing(Vec<String>),
    Refused(String),
}

/// What `record` does with one probed root, given its current record.
pub fn record_outcome(
    place: &str,
    probe: &PackageRoot,
    current: Option<&Record>,
    replace_id: bool,
) -> RecordOutcome {
    let root = dotted(&probe.path);
    let link = match (&probe.status[..], &probe.link) {
        ("present", Some(link)) => link,
        _ => return RecordOutcome::Missing(evaluate(place, probe, current).steps),
    };
    let (Some(id), Some(version), Some(digest)) =
        (link.package_id, link.version, probe.digest.clone())
    else {
        return RecordOutcome::Refused(format!(
            "unreadable PackageLink (PackageId {}, VersionNumber {:?})",
            link.raw_id.as_deref().unwrap_or("?"),
            link.version
        ));
    };
    let new = Record {
        id,
        version,
        digest,
    };
    let Some(old) = current else {
        return RecordOutcome::Recorded(new);
    };
    if old.id != id {
        if replace_id {
            return RecordOutcome::Recorded(new);
        }
        return RecordOutcome::Refused(format!(
            "foreign: PackageId {id}, but manifest.json records {}; insert package {} here, or pass --replace-id if {id} is the new shared {root}",
            old.id, old.id
        ));
    }
    if version < old.version {
        return RecordOutcome::Refused(format!(
            "behind: version {version} is older than the recorded {}; update this copy (AutoUpdate or Update All) or record from a current place",
            old.version
        ));
    }
    if version == old.version && new.digest != old.digest {
        return RecordOutcome::Refused(format!(
            "changed: the copy has edits that version {version} does not hold; right-click {root} → Publish to Package first, or revert the copy"
        ));
    }
    if new == *old {
        return RecordOutcome::Unchanged;
    }
    RecordOutcome::Recorded(new)
}

pub(crate) fn record(
    root: &Path,
    place: &str,
    studio_id: Option<&str>,
    mcp_cmd: Option<&str>,
    replace_id: bool,
) -> Result<i32> {
    let mut manifest = read_manifest(root)?;
    let places = organize::manifest_places(&manifest)?;
    ensure!(
        places.iter().any(|p| p == place),
        "place {place} is not in manifest.json places ({})",
        places.join(", ")
    );
    let records = recorded(&manifest)?;
    let (mut rpc, expected) = connect(root, place, studio_id, mcp_cmd)?;
    let (names, children) = place_hints(&manifest);
    let probe = rpc.probe_packages(&roots(), &names, &children)?;
    ensure!(
        probe.place_id == expected,
        "wrong-place: the Studio has place {} open, but AGENTS.md maps {expected}",
        probe.place_id
    );
    let mut updates = Vec::new();
    let mut failed = 0;
    for root_probe in &probe.roots {
        let key = dotted(&root_probe.path);
        match record_outcome(place, root_probe, records.get(&key), replace_id) {
            RecordOutcome::Recorded(r) => {
                println!(
                    "packages-record|{place}|{key}|RECORDED|id={}|version={}|digest={}|scripts={}",
                    r.id, r.version, r.digest, root_probe.scripts
                );
                updates.push((key.clone(), r));
            }
            RecordOutcome::Unchanged => {
                println!("packages-record|{place}|{key}|UNCHANGED");
            }
            RecordOutcome::Missing(steps) => {
                failed += 1;
                println!("packages-record|{place}|{key}|MISSING|no PackageLink to record");
                for step in steps {
                    println!("packages-step|{place}|{key}|{step}");
                }
            }
            RecordOutcome::Refused(reason) => {
                failed += 1;
                println!("packages-record|{place}|{key}|REFUSED|{reason}");
            }
        }
        if root_probe.place_code_count > 0 {
            println!(
                "packages-record|{place}|{key}|WARN|place-code-in-package: {}",
                root_probe.place_code.join(", ")
            );
        }
    }
    if !updates.is_empty() {
        let object = manifest.as_object_mut().unwrap();
        let packages = object
            .entry("packages")
            .or_insert_with(|| Value::Object(Map::new()));
        let packages = packages
            .as_object_mut()
            .ok_or_else(|| anyhow!("manifest packages: an object is required"))?;
        for (key, r) in &updates {
            packages.insert(
                key.clone(),
                json!({"id": r.id, "version": r.version, "digest": r.digest}),
            );
        }
        write_manifest(root, &manifest)?;
    }
    println!(
        "packages-record|{place}|DONE|recorded={}|failed={failed}",
        updates.len()
    );
    Ok(if failed == 0 { 0 } else { 2 })
}

fn status(
    root: &Path,
    place: Option<&str>,
    studio_id: Option<&str>,
    mcp_cmd: Option<&str>,
) -> Result<i32> {
    let manifest = read_manifest(root)?;
    recorded(&manifest)?;
    let places = organize::manifest_places(&manifest)?;
    let selected: Vec<String> = match place {
        Some(p) => {
            ensure!(
                places.iter().any(|x| x == p),
                "place {p} is not in manifest.json places ({})",
                places.join(", ")
            );
            vec![p.to_string()]
        }
        None => places,
    };
    let mapping = crate::studio::read_places_block(&root.join("AGENTS.md"))?;
    let mut rpc = StudioRpc::new(mcp_cmd, 60)?;
    let studios = rpc.list_studios()?;
    let mut checked = 0;
    let mut problems = 0;
    for place in &selected {
        let Some(expected) = mapping.get(place).copied() else {
            println!(
                "packages-status|{place}|UNMAPPED|no PlaceId in the AGENTS.md `## places` block"
            );
            continue;
        };
        let entry = studios.iter().find(|s| {
            s["place_id"].as_u64() == Some(expected) && studio_id.is_none_or(|id| s["id"] == id)
        });
        let Some(entry) = entry else {
            println!("packages-status|{place}|NOT-CHECKED|place {expected} is not open in Studio");
            continue;
        };
        checked += 1;
        let result = organize::check_studio_entry(entry, expected).and_then(|()| {
            rpc.set_target(entry["id"].as_str().unwrap_or_default());
            check_place(&mut rpc, &manifest, place, expected)
        });
        match result {
            Ok(reports) => {
                for r in reports {
                    if !r.current() {
                        problems += 1;
                    }
                    let show = |v: Option<u64>| v.map_or("-".to_string(), |v| v.to_string());
                    println!(
                        "packages-status|{place}|{}|{}|id={}|version={}|{}",
                        r.root,
                        r.states.join(","),
                        show(r.id),
                        show(r.version),
                        r.details.join("; ")
                    );
                    for step in r.steps {
                        println!("packages-step|{place}|{}|{step}", r.root);
                    }
                }
            }
            Err(e) => {
                problems += 1;
                println!("packages-status|{place}|REFUSED|{e:#}");
            }
        }
    }
    Ok(if checked > 0 && problems == 0 { 0 } else { 2 })
}

/// `check project` findings for one open place: errors for missing, behind, foreign and
/// place-code roots; notes for changed, ahead and current ones. Without recorded packages it
/// probes nothing and returns one note.
pub fn project_findings(
    rpc: &mut StudioRpc,
    manifest: &Value,
    place: &str,
    expected: u64,
) -> (Vec<String>, Vec<String>) {
    match recorded(manifest) {
        Ok(r) if r.is_empty() => {
            return (
                Vec::new(),
                vec![format!(
                    "packages:{place}|NONE-RECORDED|convert P1–P8 to Roblox Packages in Studio, then run `harness packages record --place {place}`"
                )],
            )
        }
        Ok(_) => {}
        Err(e) => return (vec![format!("{e:#}")], Vec::new()),
    }
    match check_place(rpc, manifest, place, expected) {
        Ok(reports) => {
            let mut errors = Vec::new();
            let mut notes = Vec::new();
            for r in reports {
                let line = format!(
                    "packages {place}: {} is {}: {}{}",
                    r.root,
                    r.states.join(","),
                    r.details.join("; "),
                    if r.steps.is_empty() {
                        String::new()
                    } else {
                        format!("; {}", r.steps.join("; "))
                    }
                );
                if r.blocking() {
                    errors.push(line);
                } else if !r.current() {
                    notes.push(line);
                }
            }
            if errors.is_empty() && notes.is_empty() {
                notes.push(format!("packages:{place}|CURRENT"));
            }
            (errors, notes)
        }
        Err(e) => (vec![format!("packages {place}: {e:#}")], Vec::new()),
    }
}

const RECORD_HELP: &str = "Usage: harness [--root PROJECT] packages record --place <Name> [--studio-id <id>] [--replace-id]

Reads the PackageId, VersionNumber and content digest of each package root (P1–P8) in the open,
cloud-saved place mapped to <Name> and stores them in manifest.json `packages`. Run it after
Convert to Package and after each Publish to Package. Refuses a root that is behind its record,
has unpublished edits, or links a different PackageId (unless --replace-id). Exit 2 when a root
has no PackageLink or is refused; the other roots are still recorded.";

const STATUS_HELP: &str =
    "Usage: harness [--root PROJECT] packages status [--place <Name> | --all] [--studio-id <id>]

Compares each open mapped place's package roots with manifest.json `packages`: missing, behind,
ahead, changed, foreign, place-code-in-package or current, with the Studio step that fixes each.
Places that are not open are reported NOT-CHECKED. Exit 2 unless every checked root is current.";

fn parse(
    args: &[OsString],
    help: &str,
    flags: &[&str],
) -> Result<Option<BTreeMap<String, String>>> {
    let mut out = BTreeMap::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let arg = arg.to_string_lossy();
        if arg == "--help" || arg == "-h" {
            println!("{help}");
            return Ok(None);
        }
        if ["--all", "--replace-id"].contains(&arg.as_ref()) && flags.contains(&arg.as_ref()) {
            out.insert(arg.into_owned(), String::new());
            continue;
        }
        if !flags.contains(&arg.as_ref()) {
            bail!("unrecognized argument: {arg}\n\n{help}")
        }
        let value = it
            .next()
            .ok_or_else(|| anyhow!("{arg} requires a value"))?
            .to_string_lossy()
            .into_owned();
        out.insert(arg.into_owned(), value);
    }
    Ok(Some(out))
}

fn project_root() -> Result<PathBuf> {
    Ok(std::env::current_dir()?)
}

/// `harness packages record`.
pub fn run_record(args: &[OsString]) -> Result<i32> {
    let Some(a) = parse(
        args,
        RECORD_HELP,
        &["--place", "--studio-id", "--mcp-cmd", "--replace-id"],
    )?
    else {
        return Ok(0);
    };
    let Some(place) = a.get("--place") else {
        eprintln!("--place is required\n\n{RECORD_HELP}");
        return Ok(2);
    };
    match record(
        &project_root()?,
        place,
        a.get("--studio-id").map(String::as_str),
        a.get("--mcp-cmd").map(String::as_str),
        a.contains_key("--replace-id"),
    ) {
        Ok(code) => Ok(code),
        Err(e) => {
            println!("packages-record|{place}|REFUSED|{e:#}");
            Ok(2)
        }
    }
}

/// `harness packages status`.
pub fn run_status(args: &[OsString]) -> Result<i32> {
    let Some(a) = parse(
        args,
        STATUS_HELP,
        &["--place", "--all", "--studio-id", "--mcp-cmd"],
    )?
    else {
        return Ok(0);
    };
    if a.contains_key("--place") && a.contains_key("--all") {
        eprintln!("pass --place or --all, not both\n\n{STATUS_HELP}");
        return Ok(2);
    }
    match status(
        &project_root()?,
        a.get("--place").map(String::as_str),
        a.get("--studio-id").map(String::as_str),
        a.get("--mcp-cmd").map(String::as_str),
    ) {
        Ok(code) => Ok(code),
        Err(e) => {
            println!("packages-status|REFUSED|{e:#}");
            Ok(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_link::PackageLinkInfo;

    const D1: &str = "fnv1a32:00000001:1";
    const D2: &str = "fnv1a32:00000002:1";

    fn root(link: Option<(u64, u64)>, digest: &str, place_code: &[&str]) -> PackageRoot {
        PackageRoot {
            path: "ReplicatedStorage/Packages".into(),
            status: "present".into(),
            class_name: Some("Folder".into()),
            link: link.map(|(id, version)| PackageLinkInfo {
                raw_id: Some(format!("rbxassetid://{id}")),
                package_id: Some(id),
                version: Some(version),
            }),
            scripts: 1,
            digest: Some(digest.into()),
            place_code: place_code.iter().map(|s| s.to_string()).collect(),
            place_code_count: place_code.len() as u64,
        }
    }

    fn rec(id: u64, version: u64, digest: &str) -> Record {
        Record {
            id,
            version,
            digest: digest.into(),
        }
    }

    #[test]
    fn roots_are_p1_to_p8() {
        let all = roots();
        assert_eq!(all.len(), 8);
        assert_eq!(dotted(&all[0]), "ReplicatedStorage.Packages");
        assert_eq!(dotted(&all[7]), "StarterPlayer.StarterPlayerScripts.Client");
    }

    #[test]
    fn evaluate_reports_each_state() {
        let r = rec(10, 3, D1);
        let state = |p: &PackageRoot, r: Option<&Record>| evaluate("Lobby", p, r).states;
        assert_eq!(state(&root(Some((10, 3)), D1, &[]), Some(&r)), ["current"]);
        assert_eq!(state(&root(None, D1, &[]), Some(&r)), ["missing"]);
        assert_eq!(state(&root(Some((10, 2)), D2, &[]), Some(&r)), ["behind"]);
        assert_eq!(state(&root(Some((10, 4)), D2, &[]), Some(&r)), ["ahead"]);
        assert_eq!(state(&root(Some((10, 3)), D2, &[]), Some(&r)), ["changed"]);
        assert_eq!(state(&root(Some((11, 3)), D1, &[]), Some(&r)), ["foreign"]);
        assert_eq!(state(&root(Some((11, 3)), D1, &[]), None), ["foreign"]);
        assert_eq!(
            state(&root(Some((10, 3)), D1, &["X/PlaceServices"]), Some(&r)),
            ["place-code-in-package"]
        );
        let missing = evaluate("Lobby", &root(None, D1, &[]), None);
        assert!(
            missing.steps[0].contains("Convert to Package"),
            "{missing:?}"
        );
        let insert = evaluate("Lobby", &root(None, D1, &[]), Some(&r));
        assert!(insert.steps[0].contains("insert package 10 from the Toolbox"));
    }

    #[test]
    fn record_refuses_unpublished_behind_and_foreign_copies() {
        let r = rec(10, 3, D1);
        let out = |p: &PackageRoot, replace| record_outcome("Lobby", p, Some(&r), replace);
        assert_eq!(
            out(&root(Some((10, 3)), D1, &[]), false),
            RecordOutcome::Unchanged
        );
        assert_eq!(
            out(&root(Some((10, 4)), D2, &[]), false),
            RecordOutcome::Recorded(rec(10, 4, D2))
        );
        for (p, prefix) in [
            (root(Some((10, 3)), D2, &[]), "changed"),
            (root(Some((10, 2)), D1, &[]), "behind"),
            (root(Some((11, 1)), D1, &[]), "foreign"),
        ] {
            match out(&p, false) {
                RecordOutcome::Refused(reason) => assert!(reason.starts_with(prefix), "{reason}"),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(
            out(&root(Some((11, 1)), D1, &[]), true),
            RecordOutcome::Recorded(rec(11, 1, D1))
        );
        assert!(matches!(
            out(&root(None, D1, &[]), false),
            RecordOutcome::Missing(_)
        ));
    }

    #[test]
    fn place_hints_name_place_scoped_components() {
        let manifest = json!({"schema": 1, "places": ["Lobby", "Match"],
            "services": "shared: Combat; Match: Round, Combat", "controllers": "Match: Movement"});
        let (names, children) = place_hints(&manifest);
        assert_eq!(
            names,
            ["PlaceServices", "PlaceControllers", "PlaceChildren"]
        );
        assert_eq!(children[SERVICES], ["Round"]);
        assert_eq!(children[CONTROLLERS], ["Movement"]);
    }
}
