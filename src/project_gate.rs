//! `harness check project`: checks a project's scaffold, guidance files and open mapped places.
use crate::gates;
use serde_json::Value;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

fn json_file(path: &Path) -> Result<Value, String> {
    let s = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&s).map_err(|e| e.to_string())
}
fn exists_link(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}
/// Where `check project` reads the project's Studio tree.
#[derive(Clone, Debug, Default)]
pub struct StudioOptions {
    /// Check only this Studio; otherwise every open Studio whose PlaceId is mapped.
    pub studio_id: Option<String>,
    /// StudioMCP command, for tests.
    pub mcp_cmd: Option<String>,
    /// Home holding the session-start record; defaults to the user's home.
    pub home: Option<PathBuf>,
}

/// The errors of `validate_report` with default options.
pub fn validate(root: &Path) -> Vec<String> {
    validate_report(root, &StudioOptions::default()).0
}

/// The last Edit-mode tree check of each place, used while a place plays. It holds findings
/// only, never script text.
fn tree_cache(home: &Path, root: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let key = hex::encode(Sha256::digest(root.to_string_lossy().as_bytes()));
    home.join(".cache/harness/project-check")
        .join(format!("{}.json", &key[..12]))
}

fn read_tree_cache(home: &Path, root: &Path) -> Value {
    json_file(&tree_cache(home, root)).unwrap_or_else(|_| serde_json::json!({}))
}

fn write_tree_cache(home: &Path, root: &Path, place: &str, entry: Value) {
    let path = tree_cache(home, root);
    let mut cache = read_tree_cache(home, root);
    if !cache.is_object() {
        cache = serde_json::json!({});
    }
    cache[place] = entry;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, cache.to_string());
}

/// File guard, session-start record and Studio tree checks.
fn studio_checks(
    root: &Path,
    manifest: &Value,
    options: &StudioOptions,
    errors: &mut Vec<String>,
    notes: &mut Vec<String>,
) {
    use crate::organize;
    for path in crate::guards::project_files(root) {
        errors.push(format!(
            "file guard: the Studio layout keeps scripts in Studio only: {path}"
        ));
    }
    match options.home.clone().or_else(dirs::home_dir) {
        Some(home) => {
            if !crate::session_start::status_file(&home, root).is_file() {
                errors.push("session start: no check is recorded; run `harness hook session-start`".into());
            } else if let Some(blocker) = crate::session_start::blocker_in(&home, root) {
                errors.push(format!("session start: blocked: {blocker}"));
            }
        }
        None => errors.push("session start: no home directory to read the record from".into()),
    }
    let places: Vec<String> = manifest["places"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    let mapping = match crate::studio::read_places_block(&root.join("AGENTS.md")) {
        Ok(m) => m,
        Err(e) => {
            errors.push(format!("places: {e:#}"));
            return;
        }
    };
    let mut mapped = Vec::new();
    for place in &places {
        match mapping.get(place) {
            Some(id) => mapped.push((place.clone(), *id)),
            None => errors.push(format!(
                "places: {place} has no PlaceId in the AGENTS.md `## places` block"
            )),
        }
    }
    if mapped.is_empty() {
        return;
    }
    let mut rpc = match crate::studio_link::StudioRpc::new(options.mcp_cmd.as_deref(), 60) {
        Ok(rpc) => rpc,
        Err(e) => {
            errors.push(format!("studio: {e:#}"));
            return;
        }
    };
    let studios = match rpc.list_studios() {
        Ok(s) => s,
        Err(e) => {
            errors.push(format!("studio: {e:#}"));
            return;
        }
    };
    let mut checked = 0;
    for (place, id) in &mapped {
        let open: Vec<&Value> = studios
            .iter()
            .filter(|s| match &options.studio_id {
                Some(wanted) => s["id"] == wanted.as_str() && s["place_id"].as_u64() == Some(*id),
                None => s["place_id"].as_u64() == Some(*id),
            })
            .collect();
        let Some(entry) = open.first() else {
            notes.push(format!("studio:{place}|SKIPPED|place {id} is not open in Studio"));
            continue;
        };
        let home = options.home.clone().or_else(dirs::home_dir);
        // A playing place answers from its last Edit check, labelled stale.
        if open.iter().any(|s| s["mode"] == "Play") {
            checked += 1;
            let cached = home
                .as_deref()
                .map(|home| read_tree_cache(home, root)[place.as_str()].clone())
                .unwrap_or(Value::Null);
            if cached.is_object() {
                notes.push(format!(
                    "studio:{place}|PLAY-MODE-STALE|the place is playing; results are from the last Edit check"
                ));
                let list = |key: &str| -> Vec<String> {
                    cached[key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_str().map(|v| format!("play-mode-stale: {v}")))
                        .collect()
                };
                errors.extend(list("errors"));
                notes.extend(list("notes"));
            } else {
                notes.push(format!(
                    "studio:{place}|PLAY-MODE-STALE|the place is playing and no Edit check is recorded; stop the playtest and rerun"
                ));
            }
            continue;
        }
        let studio = entry["id"].as_str().unwrap_or_default().to_string();
        let result = (|| -> anyhow::Result<(Vec<String>, Vec<String>, Vec<String>)> {
            if entry["file"].as_str().is_some_and(|f| !f.is_empty()) {
                anyhow::bail!("local-place: a local file is open, not the cloud-saved place");
            }
            let manifest_layout = organize::layout(manifest, place)?;
            rpc.set_target(&studio);
            let probes = organize::probe(
                &mut rpc,
                &organize::probe_paths(&manifest_layout, &[]),
                *id,
            )?;
            let findings = organize::tree_findings(&manifest_layout, place, &probes);
            let (package_errors, mut package_notes) =
                crate::packages::project_findings(&mut rpc, manifest, place, *id);
            package_notes.extend(crate::transfer::stale_support(&mut rpc, place, &studio)?);
            Ok((findings, package_errors, package_notes))
        })();
        checked += 1;
        match result {
            Ok((findings, package_errors, package_notes)) => {
                if let Some(home) = home.as_deref() {
                    let errors: Vec<&String> = findings.iter().chain(&package_errors).collect();
                    write_tree_cache(
                        home,
                        root,
                        place,
                        serde_json::json!({"errors": errors, "notes": package_notes}),
                    );
                }
                if findings.is_empty() {
                    notes.push(format!("studio:{place}|READY|studio={studio}"));
                }
                errors.extend(findings);
                errors.extend(package_errors);
                notes.extend(package_notes);
            }
            Err(e) => errors.push(format!("studio {place}: {e:#}")),
        }
    }
    if checked == 0 {
        errors.push(match &options.studio_id {
            Some(id) => format!("studio: {id} has no mapped place open"),
            None => "studio: no mapped place is open in Studio; open one and rerun".into(),
        });
    }
}

/// Errors, then notes such as places skipped because no Studio has them open.
pub fn validate_report(root: &Path, options: &StudioOptions) -> (Vec<String>, Vec<String>) {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut errors = Vec::new();
    let mut notes = Vec::new();
    if !root.join(".roblox").is_file() {
        errors.push("marker: .roblox is absent".into());
    }
    let dep = root.join("rblx-harness");
    if gates::project_harness_root(&root).is_none() {
        errors.push("submodule: rblx-harness is absent, invalid, or not registered from the required GitHub URL".into());
    }
    let manifest = match json_file(&root.join("manifest.json")) {
        Ok(v) if v.is_object() && v["schema"] == 1 => v,
        Ok(_) => {
            errors.push("manifest: schema 1 is required".into());
            Value::Null
        }
        Err(e) => {
            errors.push(format!("manifest: {e}"));
            Value::Null
        }
    };
    let places = manifest
        .get("places")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if places.is_empty() {
        errors.push("places: at least one place is required".into());
    }
    for name in ["AGENTS.md", "CLAUDE.md", "README.md", "TOOLS.md"] {
        if !root.join(name).is_file() {
            errors.push(format!("template output is absent: {name}"));
        }
    }
    let names = [".agents", ".claude", ".codex", ".serena", ".roblox"];
    let probes = [
        ".agents/.rblx-harness-probe",
        ".claude/.rblx-harness-probe",
        ".codex/.rblx-harness-probe",
        ".serena/.rblx-harness-probe",
        ".roblox",
    ];
    let mut args = vec!["ls-files", "-z", "--"];
    args.extend(names);
    let (rc, tracked, detail) = gates::git(&root, &args);
    let mut args = vec!["check-ignore", "--no-index", "--"];
    args.extend(probes);
    let (irc, ignored, _) = gates::git(&root, &args);
    for (name, probe) in names.iter().zip(probes) {
        if rc != 0 {
            errors.push(format!("local state: cannot inspect {name}: {detail}"));
        } else if tracked
            .split('\0')
            .any(|p| p == *name || p.starts_with(&format!("{name}/")))
        {
            errors.push(format!("local state must not be tracked: {name}"));
        }
        if irc != 0 || !ignored.lines().any(|p| p == probe) {
            errors.push(format!("local state is not ignored: {name}"));
        }
    }
    match std::fs::read_to_string(root.join(".codex/config.toml")) {
        Ok(s) => {
            if let Err(e) = s.parse::<toml::Value>() {
                errors.push(format!("Codex config: {e}"));
            }
        }
        Err(e) => errors.push(format!("Codex config: {e}")),
    }
    match json_file(&root.join(".claude/settings.json")) {
        Ok(v) => {
            if !v.is_object() {
                errors.push("Claude settings: an object is required".into());
            }
        }
        Err(e) => errors.push(format!("Claude settings: {e}")),
    }
    if let Err(e) = gates::codex_agents(&root) {
        errors.push(format!("agents: {e}"));
    }
    if let Err(e) = gates::claude_agents(&root) {
        errors.push(format!("Claude agents: {e}"));
    }
    for skill in gates::SKILLS {
        for (prefix, label) in [
            (".agents/skills", "skill"),
            (".claude/skills", "Claude skill"),
        ] {
            if !root.join(prefix).join(skill).join("SKILL.md").is_file() {
                errors.push(format!("{label} is absent: {skill}"));
            }
        }
    }
    if exists_link(&root.join(".agents/skills/rblx-new-game")) {
        errors.push("rblx-new-game must not be installed inside a managed project".into());
    }
    if exists_link(&root.join(".claude/skills/rblx-new-game")) {
        errors.push("rblx-new-game must not be installed in project Claude skills".into());
    }
    let assets = manifest
        .get("assets")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(Value::Array(vec![]));
    if let Some(a) = assets.as_array().filter(|a| a.iter().all(Value::is_string)) {
        let asset_names: Vec<&str> = a.iter().filter_map(Value::as_str).collect();
        let mut unknown: Vec<_> = asset_names
            .iter()
            .copied()
            .filter(|n| !["packages", "services", "controllers"].contains(n))
            .collect();
        unknown.sort();
        unknown.dedup();
        if !unknown.is_empty() {
            errors.push(format!(
                "manifest has unknown assets: {}",
                unknown.join(", ")
            ));
        }
    } else {
        errors.push("manifest assets must be a list of names".into());
    }
    let agents = root.join(".agents");
    if agents.is_dir() {
        for e in walkdir::WalkDir::new(agents)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
            if e.path_is_symlink() && !e.path().exists() {
                errors.push(format!(
                    "dead symlink: {}",
                    e.path().strip_prefix(&root).unwrap_or(e.path()).display()
                ));
            }
        }
    }
    for p in [
        "Cargo.lock",
        "Cargo.toml",
        "TOOLS.md",
        "src/main.rs",
        "src/lib.rs",
        "src/api.rs",
        "src/buffer.rs",
        "src/checks.rs",
        "src/coord.rs",
        "src/gates.rs",
        "src/hooks.rs",
        "src/offline.rs",
        "src/profile.rs",
        "src/project_gate.rs",
        "src/scaffold.rs",
        "src/session.rs",
        "src/setup.rs",
        "src/studio.rs",
        "src/types.rs",
        "src/verify.rs",
    ] {
        if !dep.join(p).is_file() {
            errors.push(format!("harness tool is absent: {p}"));
        }
    }
    errors.extend(crate::docs::check_tools(&root));
    errors.extend(crate::doc_links::check(&root));
    studio_checks(&root, &manifest, options, &mut errors, &mut notes);
    (errors, notes)
}
/// The stdout lines of a check. Without errors, the notes that only name a place's normal state
/// join one READY line. With errors, every note prints and a FAILED line closes the output, so a
/// pipe that hides the exit code still shows the result.
pub fn report_lines(errors: &[String], notes: &[String]) -> Vec<String> {
    let normal = |note: &&String| {
        errors.is_empty() && matches!(note.split('|').nth(1), Some("READY" | "SKIPPED" | "CURRENT"))
    };
    let (normal, other): (Vec<&String>, Vec<&String>) = notes.iter().partition(normal);
    let mut lines: Vec<String> = other
        .iter()
        .map(|note| format!("project-gate|NOTE|{note}"))
        .collect();
    lines.push(if errors.is_empty() {
        let mut line = "project-gate|READY".to_string();
        for note in normal {
            line.push_str(&format!("|{}", note.replace('|', " ")));
        }
        line
    } else {
        format!("project-gate|FAILED|errors={}", errors.len())
    });
    lines
}

/// `harness check project [--studio-id <id>]`: prints the report; errors go to stderr.
pub fn run(args: &[OsString]) -> anyhow::Result<i32> {
    let mut root = std::env::current_dir()?;
    let mut options = StudioOptions::default();
    let mut i = 0;
    while i < args.len() {
        let value = args.get(i + 1).map(|v| v.to_string_lossy().into_owned());
        match (args[i].to_str().unwrap_or(""), value) {
            ("--project-root", Some(v)) => root = PathBuf::from(v),
            ("--studio-id", Some(v)) => options.studio_id = Some(v),
            ("--mcp-cmd", Some(v)) => options.mcp_cmd = Some(v),
            _ => anyhow::bail!("unrecognized argument: {}", args[i].to_string_lossy()),
        }
        i += 2;
    }
    let (errors, notes) = validate_report(&root, &options);
    for error in &errors {
        eprintln!("project-gate|ERROR|{error}");
    }
    for line in report_lines(&errors, &notes) {
        println!("{line}");
    }
    Ok(if errors.is_empty() { 0 } else { 2 })
}
