//! Leases that reserve file and Studio scopes for one agent across worktrees and projects.
use anyhow::{anyhow, bail, ensure, Context, Result};
use clap::Parser;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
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
    /// scopes conflict across every project and worktree, because the place is shared.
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
    /// Seconds to wait in line for a busy drive scope, first come first served.
    #[arg(long, default_value_t = 0, requires = "drive")]
    wait: u64,
    #[arg(long)]
    overlap: bool,
    #[arg(long, default_value = "HEAD")]
    base: String,
}

/// Runs Git in `root`. `None` means that no Git repository holds the folder.
fn git(root: &Path, args: &[&str]) -> Result<Option<String>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .output()
        .context("cannot run git")?;
    if out.status.success() {
        let text = String::from_utf8_lossy(&out.stdout);
        return Ok(Some(text.trim_end_matches('\n').to_owned()));
    }
    let error = String::from_utf8_lossy(&out.stderr);
    if error.contains("not a git repository (or any") {
        return Ok(None);
    }
    bail!("git {}: {}", args.join(" "), error.trim())
}
/// The folder whose leases an agent in `dir` holds: its Git worktree root, or its project root
/// outside Git.
fn lease_root(dir: &Path) -> Result<PathBuf> {
    match git(dir, &["rev-parse", "--show-toplevel"])? {
        Some(top) => resolve(Path::new(&top)),
        None => Ok(crate::find_root(dir)),
    }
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
        bail!("invalid owner {s:?}: pass --owner with 1-160 letters, digits or _ . / : -")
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

/// Longest `--wait` in seconds, and how often a waiter looks again.
const WAIT_MAX: u64 = 3600;
const WAIT_POLL: Duration = Duration::from_secs(1);
/// Seconds after its last look that a waiter loses its place in the drive line.
const WAITER_TTL: f64 = 15.0;

/// The owners in line for the drive scope, first come first.
fn drive_line(tx: &Connection, now: f64) -> Result<Vec<String>> {
    tx.execute("DELETE FROM drive_waiters WHERE seen<?", [now - WAITER_TTL])?;
    let mut stmt = tx.prepare("SELECT owner FROM drive_waiters ORDER BY id")?;
    let owners = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(owners)
}

/// Keeps `owner`'s place in the drive line, or with `stay` false gives it up.
fn stand_in_line(tx: &Connection, owner: &str, stay: bool, now: f64) -> Result<()> {
    if stay {
        tx.execute(
            "INSERT INTO drive_waiters (owner,seen) VALUES (?,?) ON CONFLICT(owner) DO UPDATE SET seen=excluded.seen",
            params![owner, now],
        )?;
    } else {
        tx.execute("DELETE FROM drive_waiters WHERE owner=?", [owner])?;
    }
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
        match parse_spec(spec).with_context(|| format!("invalid instance path {spec:?}"))? {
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
            bail!("invalid instance path {path:?}: join nonempty names with `/`")
        }
        result.push(format!("{STUDIO}{}/{path}", place_id.unwrap_or(0)));
    }
    Ok(result)
}

/// File scopes compare within one worktree; Studio scopes compare across all of them and across
/// projects.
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
            bail!("invalid scope {name:?}: use a project-relative path without `..`")
        }
        let absolute = resolve(&root.join(p))?;
        let rel = absolute
            .strip_prefix(root)
            .with_context(|| format!("scope {name:?} resolves outside {}", root.display()))?;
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
        bail!("name 1 to 100 scopes with --path, --instance or --drive")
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
/// Whether the process `pid` runs.
pub(crate) fn alive(pid: i64) -> bool {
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
/// Every store's leases on Studio places, so that they conflict across projects.
const SHARED: &str = "shared.studio_leases";
const TABLES: &str = "CREATE TABLE IF NOT EXISTS leases (lease INTEGER PRIMARY KEY AUTOINCREMENT, owner TEXT UNIQUE NOT NULL, parent TEXT, worktree TEXT NOT NULL, paths TEXT NOT NULL, pid INTEGER, expires REAL NOT NULL);
CREATE TABLE IF NOT EXISTS drive_waiters (id INTEGER PRIMARY KEY AUTOINCREMENT, owner TEXT UNIQUE NOT NULL, seen REAL NOT NULL);
CREATE TABLE IF NOT EXISTS shared.studio_leases (store TEXT NOT NULL, lease INTEGER NOT NULL, owner TEXT NOT NULL, parent TEXT, worktree TEXT NOT NULL, paths TEXT NOT NULL, pid INTEGER, expires REAL NOT NULL, PRIMARY KEY (store, lease));";

fn cache_dir() -> Result<PathBuf> {
    let home = dirs::home_dir().context("the home folder is unavailable")?;
    Ok(home.join(".cache/harness/coord"))
}
/// The lease store for `root`: in Git's common directory, which its worktrees share, or under
/// `~/.cache/harness/coord/` by project root when no Git repository holds it.
fn store_path(root: &Path) -> Result<PathBuf> {
    let Some(top) = git(root, &["rev-parse", "--show-toplevel"])? else {
        let key = hex::encode(Sha256::digest(root.to_string_lossy().as_bytes()));
        return Ok(cache_dir()?.join(format!("{}.sqlite3", &key[..12])));
    };
    let top = resolve(Path::new(&top))?;
    ensure!(
        top == root,
        "{} is not a Git worktree root; pass --root {}",
        root.display(),
        top.display()
    );
    let common = git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?
    .context("Git's common directory is unavailable")?;
    Ok(PathBuf::from(common).join("harness/coord.sqlite3"))
}
/// The database file to open for `path`, made ready when `create` is set. A file that does not
/// exist yet reads as an empty database in memory.
fn database(path: &Path, create: bool) -> Result<PathBuf> {
    let dir = path.parent().context("the lease store has no folder")?;
    for part in [path, dir] {
        if fs::symlink_metadata(part).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!("the lease store {} is a symlink", part.display())
        }
    }
    if path.exists() {
        return Ok(path.to_path_buf());
    }
    if !create {
        return Ok(PathBuf::from(":memory:"));
    }
    if !dir.exists() {
        fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(path.to_path_buf())
}
/// Opens the lease store for `root` with the shared Studio leases attached. Returns the
/// connection and the store's name in the shared table.
fn open(root: &Path, create: bool) -> Result<(Connection, String)> {
    let path = store_path(root)?;
    let shared = cache_dir()?.join("studio.sqlite3");
    let db = Connection::open(database(&path, create)?)
        .with_context(|| format!("cannot open the lease store {}", path.display()))?;
    db.busy_timeout(Duration::from_secs(1))?;
    db.execute(
        "ATTACH DATABASE ? AS shared",
        [database(&shared, create)?.to_string_lossy()],
    )
    .with_context(|| format!("cannot open the lease store {}", shared.display()))?;
    db.execute_batch(TABLES)?;
    #[cfg(unix)]
    if create {
        use std::os::unix::fs::PermissionsExt;
        for file in [&path, &shared] {
            fs::set_permissions(file, fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok((db, path.to_string_lossy().into_owned()))
}
/// Reads this store's leases, or with `except` the shared leases of every other store. Leases
/// whose process died are dropped.
fn load(db: &Connection, except: Option<&str>) -> Result<Vec<Lease>> {
    let (table, filter) = match except {
        Some(_) => (SHARED, "store <> ?1"),
        None => ("leases", "?1 IS NULL"),
    };
    let mut stmt = db.prepare(&format!(
        "SELECT lease, owner, parent, worktree, paths, pid, expires FROM {table} WHERE {filter} LIMIT 1001"
    ))?;
    let mut rows = stmt.query([except])?;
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
            bail!("the stored lease {id} of {owner} is invalid")
        }
        identity(&owner)?;
        if let Some(p) = &parent {
            identity(p)?
        }
        if let Some(p) = pid {
            if !(1..(1i64 << 31)).contains(&p) {
                bail!("the stored lease {id} of {owner} has an invalid pid")
            }
            if !alive(p) {
                dead.push(p);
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
            bail!("the lease store holds more than 1000 leases")
        }
    }
    drop(rows);
    drop(stmt);
    for pid in dead {
        db.execute(&format!("DELETE FROM {table} WHERE pid=?"), [pid])?;
    }
    Ok(out)
}
/// Reads the Studio leases of every other store. Leases of a store whose file is gone are dropped.
fn load_shared(db: &Connection, store: &str) -> Result<Vec<Lease>> {
    let stores: Vec<String> = db
        .prepare(&format!("SELECT DISTINCT store FROM {SHARED}"))?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for gone in stores.iter().filter(|s| !Path::new(s).exists()) {
        db.execute(&format!("DELETE FROM {SHARED} WHERE store=?"), [gone])?;
    }
    load(db, Some(store))
}
/// Rewrites this store's rows in the shared table from its leases that name a Studio place.
/// The drive scope names none, so it stays within the store.
fn publish(db: &Connection, store: &str) -> Result<()> {
    db.execute(&format!("DELETE FROM {SHARED} WHERE store=?"), [store])?;
    for lease in load(db, None)? {
        let places: Vec<&String> = lease
            .paths
            .iter()
            .filter(|p| p.starts_with(STUDIO) && *p != DRIVE)
            .collect();
        if places.is_empty() {
            continue;
        }
        db.execute(
            &format!("INSERT INTO {SHARED} (store,lease,owner,parent,worktree,paths,pid,expires) VALUES (?,?,?,?,?,?,?,?)"),
            params![
                store,
                lease.id,
                lease.owner,
                lease.parent,
                lease.worktree,
                serde_json::to_string(&places)?,
                lease.pid,
                lease.expires
            ],
        )?;
    }
    Ok(())
}
/// The answer for scopes that `held` leases cover: the owners, and who holds what until when.
/// An expired lease makes the state unknown, because its owner may still be writing.
fn held_by(held: &[&Lease], now: f64) -> Value {
    let expired = held.iter().any(|r| r.expires <= now);
    let causes: Vec<String> = held
        .iter()
        .take(10)
        .map(|r| {
            let left = (r.expires - now).round() as i64;
            let time = if r.expires <= now {
                format!("expired {} s ago and was not ended", -left)
            } else {
                format!("expires in {left} s")
            };
            format!("{} holds {} from {}; its lease {time}", r.owner, r.paths.join(", "), r.worktree)
        })
        .collect();
    json!({
        "state": if expired {"unknown"} else {"busy"},
        "owners": held.iter().take(10).map(|r| &r.owner).collect::<Vec<_>>(),
        "omitted": held.len().saturating_sub(10),
        "error": causes.join(". "),
    })
}
fn operate(args: &Args, root: &Path) -> Result<Value> {
    if args.overlap && args.action != "check" {
        bail!("--overlap goes with check")
    }
    if args.lease.is_some_and(|x| x < 1) {
        bail!("--lease must be the number that begin returned")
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
            bail!("name 1 to 100 scopes with --path, --instance or --drive")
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
    ensure!(
        (30..=3600).contains(&args.ttl),
        "--ttl must be 30 to 3600 seconds"
    );
    if args.action == "begin" {
        ensure!(owner != args.parent, "--parent must differ from --owner");
        if let Some(p) = args.pid {
            ensure!(
                (1..(1i64 << 31)).contains(&p) && alive(p),
                "--pid {p} is not a running process"
            );
        }
    }
    if args.action == "end" && args.lease.is_none() {
        bail!("end needs --lease")
    }
    let (mut db, store) = open(root, args.action == "begin")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut rows = load(&tx, None)?;
    let shared = load_shared(&tx, &store)?;
    let root = root.to_string_lossy();
    let now = now();
    purge_expired_drive(&tx, &mut rows, now)?;
    let line = drive_line(&tx, now)?;
    let drives = |r: &Lease| r.paths.iter().any(|p| p == DRIVE);
    let mut result = match args.action.as_str() {
        "begin" => {
            let owner = owner.as_deref().unwrap();
            let paths = selected.as_ref().unwrap();
            let existing = rows.iter().find(|r| r.owner == owner);
            // A new taker lets the first in line go before it.
            let next = line
                .first()
                .filter(|w| args.drive && *w != owner && !existing.is_some_and(drives));
            if let Some(r) = existing.filter(|r| r.worktree != root || r.parent != args.parent) {
                json!({"state":"stale","error":format!(
                    "{owner} already holds lease {} in {} with parent {}; end it there or pass another --owner",
                    r.id, r.worktree, r.parent.as_deref().unwrap_or("none")
                )})
            } else {
                let busy: Vec<_> = rows
                    .iter()
                    .chain(&shared)
                    .filter(|r| r.owner != owner && clashes(r, &root, paths))
                    .collect();
                let blocked = !busy.is_empty() || next.is_some();
                if args.drive {
                    stand_in_line(&tx, owner, blocked && args.wait > 0, now)?;
                }
                if !busy.is_empty() {
                    held_by(&busy, now)
                } else if let Some(next) = next {
                    json!({"state":"busy","owners":[],"omitted":0,"error":format!(
                        "{next} is next in line to drive Studio; pass --wait <seconds> to stand in line"
                    )})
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
                        bail!("the lease store holds 1000 leases; end some first")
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
                    None => json!({"state":"stale","error":format!(
                        "{} holds no lease {id} in {root}: it was ended or replaced, or its process died; begin again",
                        owner.as_deref().unwrap_or("this owner")
                    )}),
                    Some(r) => {
                        let outside: Vec<&str> = selected
                            .iter()
                            .flatten()
                            .filter(|p| {
                                !r.paths.iter().any(|scope| {
                                    scope == "."
                                        || *p == scope
                                        || p.strip_prefix(scope).is_some_and(|x| x.starts_with('/'))
                                })
                            })
                            .map(String::as_str)
                            .collect();
                        if outside.is_empty() {
                            tx.execute(
                                "UPDATE leases SET expires=max(expires, ?) WHERE lease=?",
                                params![now + args.ttl as f64, id],
                            )?;
                            json!({"state":"owned","lease":id})
                        } else {
                            json!({"state":"outsideScope","error":format!(
                                "lease {id} covers {}, not {}; begin again with every scope",
                                r.paths.join(", "), outside.join(", ")
                            )})
                        }
                    }
                }
            } else {
                let busy: Vec<_> = rows
                    .iter()
                    .chain(&shared)
                    .filter(|r| match selected.as_ref() {
                        Some(p) => clashes(r, &root, p),
                        None => r.worktree == root,
                    })
                    .collect();
                if busy.is_empty() {
                    json!({"state":"clear","owners":[],"omitted":0})
                } else {
                    held_by(&busy, now)
                }
            }
        }
    };
    let lease = result["lease"].as_i64();
    if args.drive || rows.iter().any(|r| Some(r.id) == lease && drives(r)) {
        let waiting: Vec<String> =
            drive_line(&tx, now)?.into_iter().filter(|w| Some(w) != owner.as_ref()).collect();
        if !waiting.is_empty() {
            result["waiting"] = json!(waiting);
        }
    }
    publish(&tx, &store)?;
    tx.commit()?;
    Ok(result)
}

/// `operate`, with a busy `--wait` request looking again each second until it holds the scope or
/// its time is up. The last look gives up its place in line.
fn operate_in_turn(args: &mut Args, root: &Path) -> Result<Value> {
    ensure!(
        args.wait == 0 || args.action == "begin",
        "--wait goes with begin --drive"
    );
    ensure!(args.wait <= WAIT_MAX, "--wait must be 0 to {WAIT_MAX} seconds");
    let deadline = Instant::now() + Duration::from_secs(args.wait);
    loop {
        if Instant::now() >= deadline {
            args.wait = 0;
        }
        let result = operate(args, root)?;
        let blocked = result["owners"].is_array();
        if !blocked || args.wait == 0 {
            return Ok(result);
        }
        std::thread::sleep(WAIT_POLL);
    }
}
fn hook() -> Result<()> {
    let mut input = Vec::new();
    std::io::stdin()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut input)?;
    if input.len() > 1024 * 1024 {
        bail!("the hook event is over 1 MiB")
    }
    let event: Value = serde_json::from_slice(&input)?;
    let obj = event.as_object().context("the hook event is not a JSON object")?;
    let owner = match obj.get("hook_event_name").and_then(Value::as_str) {
        Some("SubagentStop") => obj.get("agent_id"),
        Some("SessionEnd") => obj.get("session_id"),
        _ => return Ok(()),
    }
    .and_then(Value::as_str)
    .context("the hook event names no agent")?;
    identity(owner)?;
    let cwd = resolve(Path::new(
        obj.get("cwd")
            .and_then(Value::as_str)
            .context("the hook event names no cwd")?,
    ))?;
    let (mut db, store) = open(&lease_root(&cwd)?, false)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute("WITH RECURSIVE ended(owner) AS (SELECT ? UNION SELECT leases.owner FROM leases JOIN ended ON leases.parent = ended.owner) DELETE FROM leases WHERE owner IN ended",[owner])?;
    publish(&tx, &store)?;
    tx.commit()?;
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

/// How `agent` stands in line for the lease its driving calls run under.
fn line_command(agent: &str) -> String {
    format!("wait your turn with `harness coord begin --drive --owner {agent}:drive --parent {agent} --wait 540`")
}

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
        .context("the hook event names no agent")?;
    identity(agent)?;
    let owner = format!("{agent}:drive");
    let top = lease_root(root)?;
    let (mut db, _) = open(&top, true)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut rows = load(&tx, None)?;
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
Its lease ends within {left} s, or when it stops. Do other work, then {}; do not stop its playtest.",
            line_command(agent)
        )));
    }
    let own = rows.iter().find(|r| r.owner == owner);
    let line = drive_line(&tx, now)?;
    if let Some(next) = line.first().filter(|w| **w != owner && own.is_none()) {
        let next = next.trim_end_matches(":drive").to_string();
        tx.commit()?;
        return Ok(Some(format!(
            "Another agent ({next}) is next in line to drive Studio. Do other work, then {}.",
            line_command(agent)
        )));
    }
    stand_in_line(&tx, &owner, false, now)?;
    let stopping = name == "start_stop_play" && event["tool_input"]["is_start"] == false;
    let expires = if stopping {
        now + DRIVE_STOP_TTL
    } else {
        own.map_or(0.0, |r| r.expires).max(now + DRIVE_TTL as f64)
    };
    match own {
        Some(r) => {
            tx.execute(
                "UPDATE leases SET expires=? WHERE lease=?",
                params![expires, r.id],
            )?;
        }
        None => {
            if rows.len() >= 1000 {
                bail!("the lease store holds 1000 leases; end some first")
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
        Err(error) => println!(
            "{}",
            json!({"systemMessage": format!("Studio drive lease unavailable: {error:#}")})
        ),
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

/// `harness coord …`: runs one lease request and prints its state as JSON.
pub fn run(args: &[OsString]) -> Result<i32> {
    let mut args =
        Args::try_parse_from(std::iter::once(OsString::from("coord")).chain(args.iter().cloned()))?;
    if args.action == "hook" {
        match hook() {
            Ok(()) => println!("{{}}"),
            Err(error) => println!(
                "{}",
                json!({"systemMessage": format!("coord cleanup unavailable: {error:#}")})
            ),
        }
        return Ok(0);
    }
    let result = (|| -> Result<Value> {
        let root = resolve(&expand(&args.root))?;
        let mut result = operate_in_turn(&mut args, &root)?;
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
        Err(error) => {
            println!(
                "{}",
                json!({"state": "unknown", "error": format!("{error:#}")})
            );
            Ok(2)
        }
    }
}
