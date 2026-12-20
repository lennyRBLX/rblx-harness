use anyhow::{anyhow, bail, Context, Result};
use clap::Parser;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    ffi::OsString,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = ".")]
    root: PathBuf,
    #[arg(value_parser = ["begin", "check", "end", "hook"])]
    action: String,
    #[arg(long)]
    owner: Option<String>,
    #[arg(long)]
    parent: Option<String>,
    #[arg(long = "path")]
    paths: Vec<String>,
    /// PlaceId that `--instance` scopes belong to.
    #[arg(long = "place-id", requires = "instances")]
    place_id: Option<u64>,
    /// Instance-path scope in that place, such as ServerScriptService/Services/Shop. Studio
    /// scopes conflict across every worktree, because the place is shared.
    #[arg(long = "instance", requires = "place_id")]
    instances: Vec<String>,
    /// Reserve the right to drive Studio: play, input and opening or closing places. One owner
    /// holds it across every worktree; an expired holder yields it.
    #[arg(long)]
    drive: bool,
    #[arg(long)]
    lease: Option<i64>,
    #[arg(long)]
    pid: Option<i64>,
    #[arg(long, default_value_t = 300)]
    ttl: i64,
    #[arg(long)]
    overlap: bool,
    #[arg(long, default_value = "HEAD")]
    base: String,
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()?;
    if !out.status.success() {
        bail!("git failed")
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_owned())
}
fn expand(path: &Path) -> PathBuf {
    if let Ok(rest) = path.strip_prefix("~") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    path.to_path_buf()
}
// Resolve existing ancestors as Path.resolve() does, including symlinks.
fn resolve(path: &Path) -> Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut ancestor = path.as_path();
    let mut suffix = Vec::new();
    while !ancestor.exists() {
        let name = ancestor
            .file_name()
            .ok_or_else(|| anyhow!("invalid path"))?;
        suffix.push(name.to_os_string());
        ancestor = ancestor.parent().ok_or_else(|| anyhow!("invalid path"))?;
    }
    let mut out = fs::canonicalize(ancestor)?;
    for name in suffix.iter().rev() {
        out.push(name);
    }
    Ok(out)
}
fn identity(s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 160
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_./:-".contains(&c))
    {
        bail!("invalid owner")
    }
    Ok(())
}
const STUDIO: &str = "studio:";
/// The Studio drive scope: one agent at a time plays, sends input or opens and closes places.
pub const DRIVE: &str = "studio:#drive";
/// How long a drive lease lasts after each driving call, and after a stop of play.
const DRIVE_TTL: i64 = 600;
const DRIVE_STOP_TTL: f64 = 60.0;

/// Drops expired leases that hold only the drive scope, so the scope passes on.
fn purge_expired_drive(tx: &Connection, rows: &mut Vec<Lease>, now: f64) -> Result<()> {
    for lease in rows.iter() {
        if lease.paths == [DRIVE] && lease.expires <= now {
            tx.execute("DELETE FROM leases WHERE lease=?", [lease.id])?;
        }
    }
    rows.retain(|lease| !(lease.paths == [DRIVE] && lease.expires <= now));
    Ok(())
}

/// Each `--instance` as an escaped `/` path. JSON arrays and `/` paths are taken as written;
/// a dot path must resolve to one script or folder in the open place through the language
/// server broker, or the request is refused.
fn resolve_instances(root: &Path, place_id: Option<u64>, instances: &[String]) -> Result<Vec<String>> {
    use crate::lsp::paths::{parse_spec, PathSpec};
    let mut out = Vec::new();
    for spec in instances {
        // A malformed path is an invalid request; only an unresolved dot path is `refused`.
        match parse_spec(spec).map_err(|_| anyhow!("invalid instance path"))? {
            PathSpec::Exact(path) => out.push(path),
            PathSpec::Dotted(_) => {
                let places =
                    crate::studio::read_places_block(&root.join("AGENTS.md")).unwrap_or_default();
                let name = places
                    .iter()
                    .find(|(_, id)| Some(**id) == place_id)
                    .map(|(name, _)| name.clone());
                let resolved = name
                    .ok_or_else(|| anyhow!("the PlaceId is not in the AGENTS.md places block"))
                    .and_then(|name| crate::lsp::resolve(root, &name, std::slice::from_ref(spec)));
                let row = match resolved {
                    Ok(reply) => reply["paths"][0].clone(),
                    Err(error) => json!({"error": format!("{error:#}")}),
                };
                match row["path"].as_str() {
                    Some(path) => out.push(path.to_string()),
                    None => bail!(
                        "bad-path: {spec} could not be resolved ({}); pass it with `/`, such as ServerScriptService/Services/Shop, or as a JSON array of names",
                        row["error"].as_str().unwrap_or("no match")
                    ),
                }
            }
        }
    }
    Ok(out)
}

/// Studio scopes as stored: `studio:<PlaceId>/<instance path>`.
fn studio_scopes(place_id: Option<u64>, instances: &[String]) -> Result<Vec<String>> {
    let mut result = Vec::new();
    for path in instances {
        if path.is_empty()
            || path.chars().count() > 4096
            || path.split('/').any(|s| s.is_empty() || s == "..")
        {
            bail!("instance scope must be a `/`-joined instance path")
        }
        result.push(format!("{STUDIO}{}/{path}", place_id.unwrap_or(0)));
    }
    Ok(result)
}

/// File scopes compare within one worktree; Studio scopes compare across all of them.
fn clashes(lease: &Lease, root: &str, paths: &[String]) -> bool {
    let split = |p: &[String]| -> (Vec<String>, Vec<String>) {
        p.iter().cloned().partition(|s| !s.starts_with(STUDIO))
    };
    let (files, studio) = split(paths);
    let (their_files, their_studio) = split(&lease.paths);
    (lease.worktree == root && overlaps(&files, &their_files)) || overlaps(&studio, &their_studio)
}

fn scopes(root: &Path, paths: &[String]) -> Result<Vec<String>> {
    let mut result = Vec::new();
    for name in paths {
        let p = Path::new(name);
        if name.is_empty()
            || name.chars().count() > 4096
            || p.is_absolute()
            || p.components().any(|c| c == Component::ParentDir)
        {
            bail!("scope must be repo-relative")
        }
        let absolute = resolve(&root.join(p))?;
        let rel = absolute.strip_prefix(root).context("outside root")?;
        let name = if rel.as_os_str().is_empty() {
            ".".to_owned()
        } else {
            rel.to_string_lossy().into_owned()
        };
        if name == ".git" || name.starts_with(".git/") {
            bail!("Git metadata cannot be leased")
        }
        result.push(name);
    }
    result.sort();
    result.dedup();
    if result.is_empty() || result.len() > 100 {
        bail!("provide 1..100 scopes")
    }
    Ok(result)
}
fn overlaps(a: &[String], b: &[String]) -> bool {
    a.iter().any(|a| {
        b.iter().any(|b| {
            a == "."
                || b == "."
                || a == b
                || a.strip_prefix(b).is_some_and(|x| x.starts_with('/'))
                || b.strip_prefix(a).is_some_and(|x| x.starts_with('/'))
        })
    })
}
fn alive(pid: i64) -> bool {
    if !(1..(1i64 << 31)).contains(&pid) {
        return true;
    }
    unsafe {
        libc::kill(pid as libc::pid_t, 0) == 0
            || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
    }
}
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
#[derive(Debug)]
struct Lease {
    id: i64,
    owner: String,
    parent: Option<String>,
    worktree: String,
    paths: Vec<String>,
    pid: Option<i64>,
    expires: f64,
}
fn open(root: &Path, create: bool) -> Result<Option<Connection>> {
    let top = resolve(Path::new(&git(root, &["rev-parse", "--show-toplevel"])?))?;
    if top != root {
        bail!("coord requires worktree root")
    }
    let common = git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let path = PathBuf::from(common).join("harness/coord.sqlite3");
    if !path.exists() && !create {
        return Ok(None);
    }
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink())
        || fs::symlink_metadata(path.parent().unwrap()).is_ok_and(|m| m.file_type().is_symlink())
    {
        bail!("state symlink")
    }
    if !path.parent().unwrap().exists() {
        fs::create_dir_all(path.parent().unwrap())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path.parent().unwrap(), fs::Permissions::from_mode(0o700))?;
        }
    }
    let db = Connection::open(&path)?;
    db.busy_timeout(Duration::from_secs(1))?;
    if create {
        db.execute_batch("CREATE TABLE IF NOT EXISTS leases (lease INTEGER PRIMARY KEY AUTOINCREMENT, owner TEXT UNIQUE NOT NULL, parent TEXT, worktree TEXT NOT NULL, paths TEXT NOT NULL, pid INTEGER, expires REAL NOT NULL)")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(Some(db))
}
fn load(db: &Connection) -> Result<Vec<Lease>> {
    let mut stmt = db.prepare("SELECT * FROM leases LIMIT 1001")?;
    let mut columns = stmt.column_names();
    columns.sort_unstable();
    if columns
        != [
            "expires", "lease", "owner", "parent", "paths", "pid", "worktree",
        ]
    {
        bail!("invalid schema")
    }
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    let mut dead = Vec::new();
    while let Some(r) = rows.next()? {
        let id: i64 = r.get("lease")?;
        let owner: String = r.get("owner")?;
        let parent: Option<String> = r.get("parent")?;
        let worktree: String = r.get("worktree")?;
        let raw: String = r.get("paths")?;
        let pid: Option<i64> = r.get("pid")?;
        let expires: f64 = r.get("expires")?;
        let paths: Vec<String> = serde_json::from_str(&raw)?;
        if id < 1
            || !Path::new(&worktree).is_absolute()
            || !expires.is_finite()
            || paths.is_empty()
            || paths.len() > 100
            || paths.iter().any(|p| {
                p.is_empty()
                    || p.chars().count() > 4096
                    || Path::new(p).is_absolute()
                    || Path::new(p).components().any(|c| c == Component::ParentDir)
            })
        {
            bail!("invalid stored lease")
        }
        identity(&owner)?;
        if let Some(p) = &parent {
            identity(p)?
        }
        if let Some(p) = pid {
            if !(1..(1i64 << 31)).contains(&p) {
                bail!("invalid pid")
            }
            if !alive(p) {
                dead.push(id);
                continue;
            }
        }
        out.push(Lease {
            id,
            owner,
            parent,
            worktree,
            paths,
            pid,
            expires,
        });
        if out.len() + dead.len() > 1000 {
            bail!("owner limit")
        }
    }
    drop(rows);
    drop(stmt);
    for id in dead {
        db.execute("DELETE FROM leases WHERE lease=?", [id])?;
    }
    Ok(out)
}
fn operate(args: &Args, root: &Path) -> Result<Value> {
    if args.overlap && args.action != "check" {
        bail!("invalid overlap")
    }
    if args.lease.is_some_and(|x| x < 1) {
        bail!("invalid lease")
    }
    let owner = args
        .owner
        .clone()
        .or_else(|| {
            std::env::var("CODEX_THREAD_ID")
                .ok()
                .filter(|x| !x.is_empty())
        })
        .or_else(|| {
            std::env::var("CLAUDE_CODE_SESSION_ID")
                .ok()
                .filter(|x| !x.is_empty())
        });
    let wants = !args.paths.is_empty() || !args.instances.is_empty() || args.drive;
    let selected = if args.action == "begin" || (args.action == "check" && wants) {
        let mut all = if args.paths.is_empty() && (!args.instances.is_empty() || args.drive) {
            Vec::new()
        } else {
            scopes(root, &args.paths)?
        };
        let instances = resolve_instances(root, args.place_id, &args.instances)?;
        all.extend(studio_scopes(args.place_id, &instances)?);
        if args.drive {
            all.push(DRIVE.to_string());
        }
        all.sort();
        all.dedup();
        if all.is_empty() || all.len() > 100 {
            bail!("provide 1..100 scopes")
        }
        Some(all)
    } else {
        None
    };
    if args.action == "begin" || args.action == "end" || args.lease.is_some() {
        identity(owner.as_deref().unwrap_or(""))?;
    }
    if let Some(p) = &args.parent {
        if args.action == "begin" {
            identity(p)?;
        }
    }
    if args.action == "begin"
        && (owner == args.parent
            || !(30..=3600).contains(&args.ttl)
            || args
                .pid
                .is_some_and(|p| !(1..(1i64 << 31)).contains(&p) || !alive(p)))
    {
        bail!("invalid parent, expiry or process")
    }
    if args.action == "end" && args.lease.is_none() {
        bail!("end requires lease")
    }
    let Some(mut db) = open(root, args.action == "begin")? else {
        return Ok(if args.lease.is_some() && args.action == "check" {
            json!({"state":"stale"})
        } else if args.action == "end" {
            json!({"state":"ended"})
        } else {
            json!({"state":"clear","owners":[],"omitted":0})
        });
    };
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut rows = load(&tx)?;
    let root = root.to_string_lossy();
    let now = now();
    purge_expired_drive(&tx, &mut rows, now)?;
    let result = match args.action.as_str() {
        "begin" => {
            let owner = owner.as_deref().unwrap();
            let paths = selected.as_ref().unwrap();
            let existing = rows.iter().find(|r| r.owner == owner);
            if existing.is_some_and(|r| r.worktree != root || r.parent != args.parent) {
                json!({"state":"stale"})
            } else {
                let busy: Vec<_> = rows
                    .iter()
                    .filter(|r| r.owner != owner && clashes(r, &root, paths))
                    .collect();
                if !busy.is_empty() {
                    json!({"state": if busy.iter().any(|r| r.expires <= now) {"unknown"} else {"busy"},"owners":busy.iter().take(10).map(|r| &r.owner).collect::<Vec<_>>(),"omitted":busy.len().saturating_sub(10)})
                } else if let Some(r) = existing.filter(|r| r.paths == *paths && r.pid == args.pid)
                {
                    tx.execute(
                        "UPDATE leases SET expires=? WHERE lease=?",
                        params![now + args.ttl as f64, r.id],
                    )?;
                    json!({"state":"owned","lease":r.id})
                } else {
                    if let Some(r) = existing {
                        tx.execute("DELETE FROM leases WHERE lease=?", [r.id])?;
                    } else if rows.len() >= 1000 {
                        bail!("owner limit")
                    }
                    tx.execute("INSERT INTO leases (owner,parent,worktree,paths,pid,expires) VALUES (?,?,?,?,?,?)", params![owner,args.parent,root.as_ref(),serde_json::to_string(paths)?,args.pid,now + args.ttl as f64])?;
                    json!({"state":"owned","lease":tx.last_insert_rowid()})
                }
            }
        }
        "end" => {
            tx.execute(
                "DELETE FROM leases WHERE owner=? AND lease=? AND worktree=?",
                params![owner, args.lease, root.as_ref()],
            )?;
            json!({"state":"ended"})
        }
        _ => {
            if let Some(id) = args.lease {
                match rows
                    .iter()
                    .find(|r| Some(&r.owner) == owner.as_ref() && r.id == id && r.worktree == root)
                {
                    None => json!({"state":"stale"}),
                    Some(r)
                        if selected.as_ref().is_some_and(|s| {
                            s.iter().any(|p| {
                                !r.paths.iter().any(|scope| {
                                    scope == "."
                                        || p == scope
                                        || p.strip_prefix(scope).is_some_and(|x| x.starts_with('/'))
                                })
                            })
                        }) =>
                    {
                        json!({"state":"outsideScope"})
                    }
                    Some(_) => {
                        tx.execute(
                            "UPDATE leases SET expires=? WHERE lease=?",
                            params![now + 300.0, id],
                        )?;
                        json!({"state":"owned","lease":id})
                    }
                }
            } else {
                let busy: Vec<_> = rows
                    .iter()
                    .filter(|r| match selected.as_ref() {
                        Some(p) => clashes(r, &root, p),
                        None => r.worktree == root,
                    })
                    .collect();
                json!({"state":if busy.iter().any(|r| r.expires <= now) {"unknown"} else if busy.is_empty() {"clear"} else {"busy"},"owners":busy.iter().take(10).map(|r| &r.owner).collect::<Vec<_>>(),"omitted":busy.len().saturating_sub(10)})
            }
        }
    };
    tx.commit()?;
    Ok(result)
}
fn hook() -> Result<()> {
    let mut input = Vec::new();
    std::io::stdin()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut input)?;
    if input.len() > 1024 * 1024 {
        bail!("input limit")
    }
    let event: Value = serde_json::from_slice(&input)?;
    let obj = event.as_object().context("invalid event")?;
    let owner = match obj.get("hook_event_name").and_then(Value::as_str) {
        Some("SubagentStop") => obj.get("agent_id"),
        Some("SessionEnd") => obj.get("session_id"),
        _ => return Ok(()),
    }
    .and_then(Value::as_str)
    .context("missing owner")?;
    identity(owner)?;
    let cwd = resolve(Path::new(
        obj.get("cwd")
            .and_then(Value::as_str)
            .context("missing cwd")?,
    ))?;
    let root = resolve(Path::new(&git(&cwd, &["rev-parse", "--show-toplevel"])?))?;
    if let Some(mut db) = open(&root, false)? {
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        load(&tx)?;
        tx.execute("WITH RECURSIVE ended(owner) AS (SELECT ? UNION SELECT leases.owner FROM leases JOIN ended ON leases.parent = ended.owner) DELETE FROM leases WHERE owner IN ended",[owner])?;
        tx.commit()?;
    }
    Ok(())
}
/// Studio MCP tools that drive Studio: play, input, character movement and opening or closing
/// places. Reads and edits do not drive.
pub const DRIVING_TOOLS: &[&str] = &[
    "start_stop_play",
    "user_keyboard_input",
    "user_mouse_input",
    "character_navigation",
    "open_place",
    "close_place",
];

/// The drive decision for one PreToolUse event: `None` allows, `Some(reason)` refuses.
fn drive(root: &Path, event: &Value) -> Result<Option<String>> {
    let tool = event["tool_name"].as_str().unwrap_or("");
    let Some(name) = tool.rsplit("__").next().filter(|_| tool.starts_with("mcp__")) else {
        return Ok(None);
    };
    if !DRIVING_TOOLS.contains(&name) {
        return Ok(None);
    }
    let agent = ["agent_id", "session_id"]
        .iter()
        .find_map(|key| event[*key].as_str().filter(|v| !v.is_empty()))
        .context("missing owner")?;
    identity(agent)?;
    let owner = format!("{agent}:drive");
    let top = resolve(Path::new(&git(root, &["rev-parse", "--show-toplevel"])?))?;
    let Some(mut db) = open(&top, true)? else {
        return Ok(None);
    };
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut rows = load(&tx)?;
    let now = now();
    purge_expired_drive(&tx, &mut rows, now)?;
    let drive = [DRIVE.to_string()];
    if let Some(holder) = rows
        .iter()
        .find(|r| r.owner != owner && r.paths.iter().any(|p| p == DRIVE))
    {
        let left = (holder.expires - now).max(0.0).ceil() as i64;
        let holder = holder.owner.trim_end_matches(":drive").to_string();
        tx.commit()?;
        return Ok(Some(format!(
            "Another agent ({holder}) is driving Studio: play, input and opening or closing places. \
Its lease ends within {left} s, or when it stops. Do other work and retry later; do not stop its playtest."
        )));
    }
    let stopping = name == "start_stop_play" && event["tool_input"]["is_start"] == false;
    let expires = if stopping {
        now + DRIVE_STOP_TTL
    } else {
        now + DRIVE_TTL as f64
    };
    match rows.iter().find(|r| r.owner == owner) {
        Some(r) => {
            tx.execute(
                "UPDATE leases SET expires=? WHERE lease=?",
                params![expires, r.id],
            )?;
        }
        None => {
            if rows.len() >= 1000 {
                bail!("owner limit")
            }
            tx.execute(
                "INSERT INTO leases (owner,parent,worktree,paths,pid,expires) VALUES (?,?,?,?,?,?)",
                params![
                    owner,
                    agent,
                    top.to_string_lossy().as_ref(),
                    serde_json::to_string(&drive)?,
                    Option::<i64>::None,
                    expires
                ],
            )?;
        }
    }
    tx.commit()?;
    Ok(None)
}

/// `harness hook drive`: a Claude Code PreToolUse hook on the Studio driving tools. It takes or
/// renews the `studio:#drive` lease for the calling agent and refuses the call while another
/// agent holds it. A stop of play shortens the lease to a minute. Always exits 0.
pub fn drive_hook(root: &Path) -> Result<i32> {
    let mut input = Vec::new();
    std::io::stdin()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut input)?;
    let event: Value = serde_json::from_slice(&input).unwrap_or(Value::Null);
    match drive(root, &event) {
        Ok(None) => println!("{{}}"),
        Ok(Some(reason)) => println!(
            "{}",
            json!({"hookSpecificOutput": {"hookEventName": "PreToolUse",
                "permissionDecision": "deny", "permissionDecisionReason": reason}})
        ),
        Err(_) => println!("{{\"systemMessage\": \"Studio drive lease unavailable\"}}"),
    }
    Ok(0)
}

/// Asks the broker to hold the leased place's baseline under the lease owner, for
/// `inspect diff --studio --key <owner>`. Best effort: the lease stands without it.
fn studio_snapshot(root: &Path, args: &Args) -> Value {
    let Some(place_id) = args.place_id else {
        return json!({"status": "unmapped"});
    };
    let places = crate::studio::read_places_block(&root.join("AGENTS.md")).unwrap_or_default();
    let Some(name) = places
        .iter()
        .find(|(_, id)| **id == place_id)
        .map(|(name, _)| name.clone())
    else {
        return json!({"status": "unmapped", "place_id": place_id});
    };
    let owner = args.owner.clone().unwrap_or_else(crate::lsp::session_key);
    match crate::lsp::snapshot(root, &owner, Some(&name)) {
        Ok(reply) => reply["places"][0].clone(),
        Err(error) => json!({"place": name, "status": "unavailable", "reason": format!("{error:#}")}),
    }
}

pub fn run(args: &[OsString]) -> Result<i32> {
    let args =
        Args::try_parse_from(std::iter::once(OsString::from("coord")).chain(args.iter().cloned()))?;
    if args.action == "hook" {
        if hook().is_ok() {
            println!("{{}}");
        } else {
            println!("{{\"systemMessage\": \"coord cleanup unavailable\"}}");
        }
        return Ok(0);
    }
    let result = (|| -> Result<Value> {
        let root = resolve(&expand(&args.root))?;
        let mut result = operate(&args, &root)?;
        if args.action == "begin" && result["state"] == "owned" && !args.instances.is_empty() {
            result["snapshot"] = studio_snapshot(&root, &args);
        }
        if args.overlap {
            let paths = if args.paths.is_empty() {
                vec![".".to_owned()]
            } else {
                args.paths.clone()
            };
            result["overlap"] = crate::offline::overlap_report(&root, &paths, &args.base);
        }
        Ok(result)
    })();
    match result {
        Ok(result) => {
            println!("{}", serde_json::to_string(&result)?);
            let ok = matches!(result["state"].as_str(), Some("owned" | "clear" | "ended"))
                && !matches!(
                    result["overlap"]["state"].as_str(),
                    Some("unknown" | "conflict")
                );
            Ok(if ok { 0 } else { 2 })
        }
        Err(error) if error.to_string().starts_with("bad-path:") => {
            println!("{}", json!({"state": "refused", "error": error.to_string()}));
            Ok(2)
        }
        Err(_) => {
            println!(
                "{{\"state\": \"unknown\", \"error\": \"coord unavailable or invalid request\"}}"
            );
            Ok(2)
        }
    }
}
