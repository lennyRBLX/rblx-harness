//! Session-start checks: harness luau-lsp and companion plugin integrity, their global installs,
//! the per-place language server report, and installed hooks that setup would change.
use anyhow::{anyhow, bail, Context as _, Result};
use fs2::FileExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

pub const LSP_NAME: &str = "luau-lsp";
pub const PLUGIN_NAME: &str = "LuauLSPCompanion.rbxmx";
const LOCK_WAIT: Duration = Duration::from_secs(60);
const BROKER_WAIT: Duration = Duration::from_secs(3);

/// Locations and machine facts a check reads. Tests point every path at temporary folders.
pub struct Context {
    /// Harness checkout root (`H`).
    pub harness: PathBuf,
    /// Home folder holding `.local/bin` and `.cache/harness`.
    pub home: PathBuf,
    /// Roblox Plugins folder, or None where Studio does not run.
    pub plugins: Option<PathBuf>,
    /// Search path used for the `command -v luau-lsp` check.
    pub path: Option<OsString>,
    /// Whether a custom luau-lsp build exists for this platform.
    pub supported: bool,
    /// Studio running state; None detects it.
    pub studio_running: Option<bool>,
    /// Harness executable that starts the language-server broker; None skips starting it.
    pub harness_exe: Option<PathBuf>,
}

impl Context {
    pub fn current() -> Result<Self> {
        let home = dirs::home_dir().ok_or_else(|| anyhow!("home folder is unavailable"))?;
        let plugins = match env::consts::OS {
            "macos" => Some(home.join("Documents/Roblox/Plugins")),
            "windows" => {
                env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Roblox/Plugins"))
            }
            _ => None,
        };
        Ok(Self {
            harness: crate::gates::harness_root(),
            home,
            plugins,
            path: env::var_os("PATH"),
            supported: env::consts::OS == "macos" && env::consts::ARCH == "aarch64",
            studio_running: None,
            harness_exe: env::current_exe().ok(),
        })
    }
}

/// Report lines in setup format, and the blocking failures among them.
#[derive(Default)]
pub struct Report {
    pub lines: Vec<String>,
    pub blockers: Vec<String>,
}

impl Report {
    fn line(&mut self, line: String) {
        self.lines.push(line);
    }
    fn block(&mut self, line: String) {
        self.blockers.push(line.clone());
        self.lines.push(line);
    }
}

/// Absolute path of the global luau-lsp that every harness command runs.
pub fn global_lsp_path(home: &Path) -> PathBuf {
    home.join(".local/bin")
        .join(format!("{LSP_NAME}{}", env::consts::EXE_SUFFIX))
}

/// The installed global luau-lsp, or an error that names the fix.
pub fn global_lsp() -> Result<PathBuf> {
    let home = dirs::home_dir().ok_or_else(|| anyhow!("home folder is unavailable"))?;
    let path = global_lsp_path(&home);
    if path.is_file() {
        return Ok(path);
    }
    bail!(
        "{} is absent; run `harness hook session-start` in a harness project to install it",
        path.display()
    )
}

/// True for a project that `harness setup --project` set up.
pub fn is_project(root: &Path) -> bool {
    root.join(".roblox").is_file() && root.join("manifest.json").is_file()
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn short(hash: &str) -> &str {
    &hash[..8.min(hash.len())]
}

fn read_sums(path: &Path) -> Result<BTreeMap<String, String>> {
    let text =
        fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut sums = BTreeMap::new();
    for line in text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
    {
        let (hash, name) = line
            .split_once(char::is_whitespace)
            .ok_or_else(|| anyhow!("malformed SHA256SUMS line: {line}"))?;
        let name = name.trim().trim_start_matches('*');
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("malformed SHA256SUMS hash for {name}");
        }
        sums.insert(name.to_string(), hash.to_ascii_lowercase());
    }
    Ok(sums)
}

/// Requirement 1: each harness copy matches SHA256SUMS. Returns verified bytes by name.
fn verify_copies(ctx: &Context, report: &mut Report) -> Option<BTreeMap<&'static str, Vec<u8>>> {
    let dir = ctx.harness.join("tools/luau-lsp");
    let sums = match read_sums(&dir.join("SHA256SUMS")) {
        Ok(sums) => sums,
        Err(error) => {
            report.block(format!("harness-copy|BLOCKED|{error:#}"));
            return None;
        }
    };
    let mut verified = BTreeMap::new();
    for name in [LSP_NAME, PLUGIN_NAME] {
        let Some(expected) = sums.get(name) else {
            report.block(format!(
                "harness-copy|BLOCKED|tools/luau-lsp/SHA256SUMS has no entry for {name}"
            ));
            continue;
        };
        match fs::read(dir.join(name)) {
            Ok(bytes) => {
                let actual = sha256(&bytes);
                if &actual == expected {
                    verified.insert(name, bytes);
                } else {
                    report.block(format!(
                        "harness-copy|BLOCKED|tools/luau-lsp/{name}|expected sha256:{} got sha256:{}; restore the harness checkout",
                        short(expected),
                        short(&actual)
                    ));
                }
            }
            Err(error) => report.block(format!(
                "harness-copy|BLOCKED|tools/luau-lsp/{name}|{error}"
            )),
        }
    }
    if verified.len() != 2 {
        return None;
    }
    report.line(format!("harness-copy|OK|{LSP_NAME},{PLUGIN_NAME}"));
    Some(verified)
}

enum Installed {
    Matched,
    Replaced,
}

/// Copy `bytes` over `dest` through a temp file in the same folder, then hash the result.
/// `backup` keeps a differing old file as `<name>.replaced-<sha8>`.
fn install(bytes: &[u8], dest: &Path, mode: u32, backup: bool) -> Result<Installed> {
    let expected = sha256(bytes);
    let old = match fs::read(dest) {
        Ok(old) => Some(old),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", dest.display())),
    };
    if old.as_deref().is_some_and(|old| sha256(old) == expected) {
        return Ok(Installed::Matched);
    }
    let dir = dest
        .parent()
        .ok_or_else(|| anyhow!("{} has no folder", dest.display()))?;
    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    staged.write_all(bytes)?;
    staged.flush()?;
    staged.as_file().sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        staged
            .as_file()
            .set_permissions(fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    if let (true, Some(old)) = (backup, &old) {
        let name = dest.file_name().unwrap_or_default().to_string_lossy();
        let kept = dir.join(format!("{name}.replaced-{}", short(&sha256(old))));
        if !kept.exists() {
            fs::write(&kept, old).with_context(|| format!("cannot keep {}", kept.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&kept, fs::Permissions::from_mode(mode))?;
            }
        }
    }
    staged
        .persist(dest)
        .map_err(|error| error.error)
        .with_context(|| format!("cannot replace {}", dest.display()))?;
    let actual = sha256(&fs::read(dest)?);
    if actual != expected {
        bail!(
            "{} hashes to sha256:{} after install, expected sha256:{}",
            dest.display(),
            short(&actual),
            short(&expected)
        );
    }
    Ok(Installed::Replaced)
}

fn which(path: Option<&OsString>, name: &str) -> Option<PathBuf> {
    env::split_paths(path?)
        .map(|dir| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)))
        .find(|candidate| candidate.is_file())
}

fn studio_running() -> bool {
    let output = if cfg!(windows) {
        Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq RobloxStudioBeta.exe", "/NH"])
            .output()
    } else {
        Command::new("pgrep").args(["-x", "RobloxStudio"]).output()
    };
    output.is_ok_and(|o| {
        o.status.success()
            && (!cfg!(windows) || String::from_utf8_lossy(&o.stdout).contains("RobloxStudioBeta"))
    })
}

fn lock(ctx: &Context) -> Result<fs::File> {
    let dir = ctx.home.join(".cache/harness/lsp");
    fs::create_dir_all(&dir)?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("install.lock"))?;
    let start = Instant::now();
    while file.try_lock_exclusive().is_err() {
        if start.elapsed() > LOCK_WAIT {
            bail!(
                "another session held {} for 60 seconds",
                dir.join("install.lock").display()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(file)
}

/// Requirements 5 and 6: start the project's language-server broker without waiting for
/// Studio, then report each place's server and plugin connection from its `/info`.
fn report_place_servers(ctx: &Context, project: &Path, report: &mut Report) {
    let has_places = crate::studio::read_places_block(&project.join("AGENTS.md"))
        .is_ok_and(|places| !places.is_empty());
    if let (Some(exe), true) = (&ctx.harness_exe, has_places) {
        let lsp = global_lsp_path(&ctx.home);
        if lsp.is_file() {
            match crate::lsp::ensure_broker(&ctx.home, project, exe, BROKER_WAIT) {
                Ok(crate::lsp::Broker::Running) => report.line("lsp-broker|OK|running".into()),
                Ok(crate::lsp::Broker::Started) => report.line("lsp-broker|STARTED".into()),
                Ok(crate::lsp::Broker::Starting) => {
                    report.line("lsp-broker|STARTING|the broker has not answered yet".into())
                }
                Err(error) => report.block(format!("lsp-broker|BLOCKED|{error:#}")),
            }
        }
    }
    report
        .lines
        .extend(crate::lsp::place_lines(&ctx.home, project));
}

/// Run requirements 1–4 and the place report. `project` is None outside a harness project.
pub fn check(ctx: &Context, project: Option<&Path>) -> Report {
    let mut report = Report::default();
    let Some(copies) = verify_copies(ctx, &mut report) else {
        report.line("luau-lsp|SKIPPED|harness copy failed verification".into());
        report.line("companion|SKIPPED|harness copy failed verification".into());
        return report;
    };
    let _lock = match lock(ctx) {
        Ok(lock) => lock,
        Err(error) => {
            report.block(format!("install-lock|BLOCKED|{error:#}"));
            return report;
        }
    };
    let lsp = global_lsp_path(&ctx.home);
    let lsp_hash = sha256(&copies[LSP_NAME]);
    if !ctx.supported {
        report.block(format!(
            "luau-lsp|BLOCKED|no custom luau-lsp build for {}/{}; add one and its SHA256SUMS entry",
            env::consts::OS,
            env::consts::ARCH
        ));
    } else {
        match install(&copies[LSP_NAME], &lsp, 0o755, true) {
            Ok(Installed::Matched) => {
                report.line(format!("luau-lsp|OK|sha256:{}", short(&lsp_hash)))
            }
            Ok(Installed::Replaced) => report.line(format!(
                "luau-lsp|INSTALLED|sha256:{}|{}",
                short(&lsp_hash),
                lsp.display()
            )),
            Err(error) => report.block(format!("luau-lsp|BLOCKED|{error:#}")),
        }
        let found = which(ctx.path.as_ref(), LSP_NAME);
        let same = found.as_ref().is_some_and(|found| {
            fs::canonicalize(found).ok().is_some()
                && fs::canonicalize(found).ok() == fs::canonicalize(&lsp).ok()
        });
        report.line(match (found, same) {
            (_, true) => format!("luau-lsp-path|OK|{}", lsp.display()),
            (Some(found), false) => format!(
                "luau-lsp-path|WARN|{} shadows {}; the harness runs the absolute path",
                found.display(),
                lsp.display()
            ),
            (None, _) => format!(
                "luau-lsp-path|WARN|luau-lsp is not on PATH; the harness runs {}",
                lsp.display()
            ),
        });
    }
    let plugin_hash = sha256(&copies[PLUGIN_NAME]);
    match &ctx.plugins {
        None => report.block(format!(
            "companion|BLOCKED|no Roblox Plugins folder on {}",
            env::consts::OS
        )),
        Some(dir) => match install(&copies[PLUGIN_NAME], &dir.join(PLUGIN_NAME), 0o644, false) {
            Ok(Installed::Matched) => {
                report.line(format!("companion|OK|sha256:{}", short(&plugin_hash)))
            }
            Ok(Installed::Replaced) => {
                let running = ctx.studio_running.unwrap_or_else(studio_running);
                report.line(format!(
                    "companion|INSTALLED|sha256:{}{}",
                    short(&plugin_hash),
                    if running {
                        "|restart Roblox Studio to load the plugin"
                    } else {
                        ""
                    }
                ))
            }
            Err(error) => report.block(format!("companion|BLOCKED|{error:#}")),
        },
    }
    if let Some(project) = project {
        if report.blockers.is_empty() {
            report_place_servers(ctx, project, &mut report);
        }
    }
    report
}

fn status_path(home: &Path, project: &Path) -> PathBuf {
    let key = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    let digest = sha256(key.to_string_lossy().as_bytes());
    home.join(".cache/harness/lsp")
        .join(format!("status-{}.json", short(&digest)))
}

fn record(home: &Path, project: &Path, report: &Report) -> Result<()> {
    let path = status_path(home, project);
    fs::create_dir_all(path.parent().unwrap())?;
    let doc = json!({
        "project": project,
        "checked_at": chrono::Utc::now().to_rfc3339(),
        "blockers": report.blockers,
        "lines": report.lines,
    });
    let mut staged = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    staged.write_all(serde_json::to_string_pretty(&doc)?.as_bytes())?;
    staged.persist(&path).map_err(|e| e.error)?;
    Ok(())
}

/// One line when the project's installed hooks differ from what setup writes today.
fn report_hooks(project: &Path, report: &mut Report) {
    let fix = format!("run `harness setup --project {} --from-state`", project.display());
    match crate::setup::stale_hooks(project) {
        Ok(stale) if stale.is_empty() => {}
        Ok(stale) => report.line(format!("hooks|STALE|{}|{fix}", stale.join(", "))),
        Err(error) => report.line(format!("hooks|STALE|{error:#}|fix it, then {fix}")),
    }
}

/// Run the check for a harness project, record it, and return the report. Outside a harness
/// project returns None and records nothing.
pub fn run_for(ctx: &Context, project: &Path) -> Option<Report> {
    if !is_project(project) {
        return None;
    }
    let mut report = check(ctx, Some(project));
    report_hooks(project, &mut report);
    if let Err(error) = record(&ctx.home, project, &report) {
        report.block(format!(
            "session-start|BLOCKED|cannot record the check: {error:#}"
        ));
        return Some(report);
    }
    Some(report)
}

/// Where the last session-start check of `project` is recorded under `home`.
pub fn status_file(home: &Path, project: &Path) -> PathBuf {
    status_path(home, project)
}

/// The recorded blocker for a project, if its last check failed.
pub fn blocker_in(home: &Path, project: &Path) -> Option<String> {
    let text = fs::read_to_string(status_path(home, project)).ok()?;
    let doc: Value = serde_json::from_str(&text).ok()?;
    let blockers: Vec<_> = doc["blockers"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (!blockers.is_empty()).then(|| blockers.join("; "))
}

/// Refuse Studio and language-server tools while the last session-start check is blocked.
pub fn ensure_ready(project: &Path) -> Result<()> {
    let Some(home) = dirs::home_dir() else {
        return Ok(());
    };
    if let Some(blocker) = blocker_in(&home, project) {
        bail!("session start is blocked: {blocker}. Fix it, then run `harness hook session-start`");
    }
    Ok(())
}

fn print(report: &Report, to_stderr: bool) {
    for line in &report.lines {
        if to_stderr {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    }
}

/// Run for `harness hook session-start`. Always exits 0 so Claude Code adds the lines to the
/// session; blockers are recorded for the MCP tools.
pub fn run_hook(args: &[OsString]) -> Result<i32> {
    if let Some(arg) = args.first() {
        bail!("unrecognized argument: {}", arg.to_string_lossy());
    }
    let project = env::current_dir()?;
    let ctx = Context::current()?;
    match run_for(&ctx, &project) {
        Some(report) => print(&report, false),
        None => println!("session-start|SKIPPED|not a harness project (.roblox and manifest.json)"),
    }
    Ok(0)
}

/// Run from MCP server start and project setup. MCP output goes to stderr to keep stdio clean.
pub fn run_quiet(project: &Path, to_stderr: bool) {
    if env::var("RBLX_HARNESS_TESTING").as_deref() == Ok("1") {
        return;
    }
    match Context::current() {
        Ok(ctx) => {
            if let Some(report) = run_for(&ctx, project) {
                print(&report, to_stderr);
            }
        }
        Err(error) => {
            let line = format!("session-start|BLOCKED|{error:#}");
            if to_stderr {
                eprintln!("{line}")
            } else {
                println!("{line}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _tmp: tempfile::TempDir,
        ctx: Context,
        project: PathBuf,
    }

    const LSP: &[u8] = b"#!/bin/sh\necho custom\n";
    const PLUGIN: &[u8] = b"<roblox></roblox>\n";

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let harness = root.join("harness");
        let dir = harness.join("tools/luau-lsp");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(LSP_NAME), LSP).unwrap();
        fs::write(dir.join(PLUGIN_NAME), PLUGIN).unwrap();
        fs::write(
            dir.join("SHA256SUMS"),
            format!(
                "{}  {LSP_NAME}\n{}  {PLUGIN_NAME}\n",
                sha256(LSP),
                sha256(PLUGIN)
            ),
        )
        .unwrap();
        let home = root.join("home");
        let project = root.join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join(".roblox"), "").unwrap();
        fs::write(project.join("manifest.json"), "{}").unwrap();
        fs::write(project.join("AGENTS.md"), "## places\n\nLobby|12768\n").unwrap();
        let ctx = Context {
            harness,
            plugins: Some(home.join("Documents/Roblox/Plugins")),
            path: Some(env::join_paths([home.join(".local/bin")]).unwrap()),
            home,
            supported: true,
            studio_running: Some(false),
            harness_exe: None,
        };
        Fixture {
            _tmp: tmp,
            ctx,
            project,
        }
    }

    fn has(report: &Report, prefix: &str) -> bool {
        report.lines.iter().any(|l| l.starts_with(prefix))
    }

    #[test]
    fn fresh_home_installs_both_files_then_matches() {
        let f = fixture();
        let report = run_for(&f.ctx, &f.project).unwrap();
        assert!(report.blockers.is_empty(), "{:?}", report.lines);
        assert!(has(
            &report,
            &format!("luau-lsp|INSTALLED|sha256:{}", &sha256(LSP)[..8])
        ));
        assert!(has(
            &report,
            &format!("companion|INSTALLED|sha256:{}", &sha256(PLUGIN)[..8])
        ));
        let lsp = global_lsp_path(&f.ctx.home);
        assert_eq!(fs::read(&lsp).unwrap(), LSP);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&lsp).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
        let again = run_for(&f.ctx, &f.project).unwrap();
        assert!(
            has(&again, &format!("luau-lsp|OK|sha256:{}", &sha256(LSP)[..8])),
            "{:?}",
            again.lines
        );
        assert!(has(&again, "companion|OK|"));
        assert!(has(&again, "luau-lsp-path|OK|"));
        assert!(
            again
                .lines
                .iter()
                .any(|l| l.starts_with("lsp:Lobby|") && l.contains("|127.0.0.1:20000|")),
            "{:?}",
            again.lines
        );
        assert_eq!(blocker_in(&f.ctx.home, &f.project), None);
    }

    #[test]
    fn changed_byte_reinstalls_and_keeps_the_old_binary() {
        let f = fixture();
        let lsp = global_lsp_path(&f.ctx.home);
        fs::create_dir_all(lsp.parent().unwrap()).unwrap();
        let old = b"#!/bin/sh\necho upstream\n";
        fs::write(&lsp, old).unwrap();
        let plugin = f.ctx.plugins.clone().unwrap().join(PLUGIN_NAME);
        fs::create_dir_all(plugin.parent().unwrap()).unwrap();
        fs::write(&plugin, b"<roblox>old</roblox>").unwrap();
        let mut ctx = f.ctx;
        ctx.studio_running = Some(true);
        let report = run_for(&ctx, &f.project).unwrap();
        assert!(report.blockers.is_empty(), "{:?}", report.lines);
        assert!(has(&report, "luau-lsp|INSTALLED|"));
        assert!(report
            .lines
            .iter()
            .any(|l| l.starts_with("companion|INSTALLED|")
                && l.ends_with("restart Roblox Studio to load the plugin")));
        assert_eq!(fs::read(&lsp).unwrap(), LSP);
        assert_eq!(fs::read(&plugin).unwrap(), PLUGIN);
        let kept = lsp.with_file_name(format!("luau-lsp.replaced-{}", &sha256(old)[..8]));
        assert_eq!(fs::read(kept).unwrap(), old);
        let plugin_dir: Vec<_> = fs::read_dir(plugin.parent().unwrap()).unwrap().collect();
        assert_eq!(
            plugin_dir.len(),
            1,
            "no plugin backup may sit in the Plugins folder"
        );
    }

    #[test]
    fn damaged_harness_copy_blocks_without_installing() {
        let f = fixture();
        let copy = f.ctx.harness.join("tools/luau-lsp").join(LSP_NAME);
        let mut bytes = fs::read(&copy).unwrap();
        bytes[0] ^= 1;
        fs::write(&copy, bytes).unwrap();
        let report = run_for(&f.ctx, &f.project).unwrap();
        assert!(
            report
                .blockers
                .iter()
                .any(|b| b.starts_with("harness-copy|BLOCKED|tools/luau-lsp/luau-lsp|")),
            "{:?}",
            report.lines
        );
        assert!(!global_lsp_path(&f.ctx.home).exists());
        assert!(!f.ctx.plugins.as_ref().unwrap().join(PLUGIN_NAME).exists());
        let blocker = blocker_in(&f.ctx.home, &f.project).unwrap();
        assert!(blocker.contains("harness-copy|BLOCKED"));
        fs::write(&copy, LSP).unwrap();
        assert!(run_for(&f.ctx, &f.project).unwrap().blockers.is_empty());
        assert_eq!(blocker_in(&f.ctx.home, &f.project), None);
    }

    #[test]
    fn path_shadow_warns_and_unsupported_platform_blocks() {
        let mut f = fixture();
        let shadow = f.ctx.home.join("other/bin");
        fs::create_dir_all(&shadow).unwrap();
        fs::write(
            shadow.join(format!("{LSP_NAME}{}", env::consts::EXE_SUFFIX)),
            b"x",
        )
        .unwrap();
        f.ctx.path =
            Some(env::join_paths([shadow.clone(), f.ctx.home.join(".local/bin")]).unwrap());
        let report = run_for(&f.ctx, &f.project).unwrap();
        assert!(report.blockers.is_empty(), "{:?}", report.lines);
        let warning = report
            .lines
            .iter()
            .find(|l| l.starts_with("luau-lsp-path|WARN|"))
            .unwrap();
        assert!(warning.contains(&shadow.display().to_string()), "{warning}");
        f.ctx.supported = false;
        let report = check(&f.ctx, None);
        assert!(report
            .blockers
            .iter()
            .any(|b| b.starts_with("luau-lsp|BLOCKED|no custom luau-lsp build")));
    }

    #[test]
    fn non_project_is_skipped() {
        let f = fixture();
        fs::remove_file(f.project.join(".roblox")).unwrap();
        assert!(run_for(&f.ctx, &f.project).is_none());
        assert!(!f.ctx.home.join(".local/bin").exists());
    }
}
