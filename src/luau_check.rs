mod map;

use anyhow::{bail, ensure, Context, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

pub(crate) fn analyzer_command(binary: &Path, tools: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .args([
            "analyze",
            "--flag:LuauSolverV2=true",
            "--platform",
            "roblox",
            "--definitions",
        ])
        .arg(format!(
            "@roblox={}",
            tools.join("globalTypes.d.luau").display()
        ))
        .arg("--base-luaurc")
        .arg(tools.join("base.luaurc"));
    command
}

pub(crate) fn sourcemap_command(binary: &Path, project: &Path, dest: &Path) -> Command {
    let mut command = Command::new(binary);
    command.arg("sourcemap").arg(project).arg("-o").arg(dest);
    command
}

pub(crate) fn execute(mut command: Command, label: &str) -> Result<(ExitStatus, String)> {
    let mut log = tempfile::tempfile()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .spawn()
        .with_context(|| {
            format!("cannot start {label}; run harness setup to install the pinned toolchain")
        })?;
    let started = Instant::now();
    let status = loop {
        let status = child.try_wait()?;
        if started.elapsed() >= Duration::from_secs(60) || log.metadata()?.len() > 4 * 1024 * 1024 {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{label} exceeded the 60-second or 4 MiB output bound; narrow the check");
        }
        if let Some(status) = status {
            break status;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    log.rewind()?;
    let mut text = String::new();
    log.read_to_string(&mut text)?;
    Ok((status, text))
}

fn project_map(root: &Path, project: Option<&str>) -> Result<Option<PathBuf>> {
    let name = if let Some(name) = project {
        ensure!(
            name.ends_with(".project.json"),
            "project must name a .project.json mapping file"
        );
        name.to_owned()
    } else {
        let mut found = BTreeSet::new();
        for entry in fs::read_dir(root)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.ends_with(".project.json") {
                found.insert(name);
            }
        }
        match found.len() {
            0 => return Ok(None),
            1 => found.pop_first().unwrap(),
            _ => bail!(
                "select a project mapping with the project argument: {}",
                found.into_iter().collect::<Vec<_>>().join(", ")
            ),
        }
    };
    Ok(Some(crate::project_file(root, &name)?))
}

fn module_path(name: &str, dir: &Path, root: &Path) -> Result<String> {
    // Roblox's reporter appends the DataModel instance path after the physical filename.
    let file = name
        .rsplit_once(" [")
        .filter(|_| name.ends_with(']'))
        .map_or(name, |(file, _)| file);
    let path = dir
        .join(file)
        .canonicalize()
        .context("cannot locate a resolved analyzer module")?;
    crate::relative_source_path(root, &path)
        .context("cannot report analyzer module relative to the project root")
}

fn analyze(root: &Path, files: &[PathBuf], project: Option<&Path>) -> Result<Value> {
    let tools = crate::gates::harness_root().join("tools");
    for file in ["globalTypes.d.luau", "base.luaurc"] {
        ensure!(
            tools.join(file).is_file(),
            "harness asset tools/{file} missing; restore the harness checkout"
        );
    }
    let lsp = crate::toolchain::pinned_tool("luau-lsp")?;
    let mut command = analyzer_command(&lsp, &tools);
    let mut graph = Command::new(&lsp);
    graph
        .args([
            "require-graph",
            "--flag:LuauSolverV2=true",
            "--platform",
            "roblox",
            "--base-luaurc",
        ])
        .arg(tools.join("base.luaurc"));
    let tmp = tempfile::tempdir()?;
    let dir = project.and_then(Path::parent).unwrap_or(root);
    if let Some(project) = project {
        let map = tmp.path().join("sourcemap.json");
        map::prepare(root, project, &map)?;
        command.arg("--sourcemap").arg(&map);
        graph.arg("--sourcemap").arg(map);
    }
    graph.current_dir(dir).env("PWD", dir).args(files);
    let (status, text) = execute(graph, "luau-lsp require-graph")?;
    ensure!(
        status.success(),
        "luau-lsp could not resolve the module graph: {}",
        text.trim().chars().take(500).collect::<String>()
    );
    let graph: Value =
        serde_json::from_str(&text).context("luau-lsp returned an invalid module graph")?;
    for node in graph["nodes"]
        .as_array()
        .context("module graph missing nodes")?
    {
        module_path(node.as_str().context("invalid module in graph")?, dir, root)?;
    }
    command.current_dir(dir).env("PWD", dir).args(files);
    let (status, text) = execute(command, "luau-lsp")?;
    if let Some(error) = text
        .lines()
        .find(|line| line.starts_with("[ERROR]") || line.contains(".luaurc: "))
    {
        bail!("{error}");
    }
    ensure!(
        matches!(status.code(), Some(0 | 1)),
        "luau-lsp exited with {status}"
    );
    let pattern = Regex::new(r"^(.+)\((\d+),(\d+)\): (TypeError|SyntaxError): (.*)$")?;
    let mut diagnostics = Vec::new();
    let mut count = 0usize;
    for row in text.lines() {
        let Some(captures) = pattern.captures(row) else {
            continue;
        };
        count += 1;
        let path = module_path(&captures[1], dir, root)?;
        diagnostics.push(json!({
            "path": path,
            "line": captures[2].parse::<usize>()?,
            "column": captures[3].parse::<usize>()?,
            "kind": &captures[4],
            "message": captures[5].chars().take(1600).collect::<String>(),
        }));
    }
    if !status.success() && count == 0 {
        let detail = text
            .lines()
            .find(|line| !line.starts_with("[INFO]") && !line.starts_with("[WARN]"));
        bail!(
            "luau-lsp did not finish a type check: {}",
            detail
                .unwrap_or("no diagnostic returned")
                .chars()
                .take(500)
                .collect::<String>()
        );
    }
    let mut report = json!({
        "status": if count == 0 { "clean" } else { "diagnostics" },
        "diagnostic_count": count,
        "truncated": count > 100,
    });
    if count > 100 {
        report["report_path"] = json!(crate::save_report(root, "type-check", &json!(diagnostics))?);
        diagnostics.truncate(100);
    }
    report["diagnostics"] = json!(diagnostics);
    Ok(report)
}

pub(crate) fn check(root: &Path, paths: &[String], project: Option<&str>) -> Result<Value> {
    ensure!(
        (1..=64).contains(&paths.len()),
        "supply 1 to 64 .lua or .luau files"
    );
    let mut files = Vec::new();
    for name in paths {
        let file = crate::project_file(root, name)?;
        ensure!(
            matches!(
                file.extension().and_then(|e| e.to_str()),
                Some("lua" | "luau")
            ),
            "expected .lua or .luau file: {name}"
        );
        if !files.contains(&file) {
            files.push(file);
        }
    }
    let mapping = project_map(root, project)?;
    let mut report = analyze(root, &files, mapping.as_deref()).unwrap_or_else(
        |e| json!({"status":"unavailable","diagnostics":[],"error":format!("{e:#}")}),
    );
    report["project"] = json!(mapping
        .as_ref()
        .map(|p| crate::relative_source_path(root, p))
        .transpose()?);
    report["paths"] = json!(files
        .iter()
        .map(|p| crate::relative_source_path(root, p))
        .collect::<Result<Vec<_>>>()?);
    Ok(report)
}
