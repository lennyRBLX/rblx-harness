//! `harness lsp serve`: the per-project broker. It runs one luau-lsp server per place, keeps
//! each server's documents in step with Studio, and answers agent tools over a Unix socket.
use super::docs::{Docs, SyncCounts};
use super::{features, page, paths::under};
use super::server::{Launch, LspChild};
use super::windows::{self, Windows};
use super::{port as port_for, probe_info, BrokerFiles};
use crate::source::{Scope, SourceCache, SourceSet};
use crate::studio_link::{
    decode_reply, is_transport_error, luau_request, BatchEntry, BatchResult, StudioRpc,
};
use anyhow::{anyhow, bail, ensure, Context as _, Result};
use fs2::FileExt;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime},
};

const SYNC_LUAU: &str = include_str!("sync.luau");
/// Diff replies larger than this fall back to a full paged read.
const DIFF_BUDGET: usize = 90 * 1024;
/// More changed scripts than this are read as a whole place (cached texts are not refetched).
const ROOTS_LIMIT: usize = 200;
const CRASH_WINDOW: Duration = Duration::from_secs(60);
const CRASH_LIMIT: usize = 5;
const RETRY_BLOCKED: Duration = Duration::from_secs(10);
/// Seconds one connector call may take.
const STUDIO_SECONDS: u64 = 30;
/// Longest wait for a place that was open to be listed again.
const SETTLE: Duration = Duration::from_secs(5);

pub struct Options {
    pub project: PathBuf,
    pub home: PathBuf,
    pub idle: Duration,
    /// StudioMCP command; None runs the installed one (or `ROBLOX_STUDIO_MCP`).
    pub studio_cmd: Option<String>,
    /// Commands that replace `ps` and `nettop` for window tags; None runs the system's.
    pub ps_cmd: Option<String>,
    pub net_cmd: Option<String>,
}

/// Writes harness edits to Studio in one commit. S5's shared batch writer replaces this.
pub(super) fn write_batch(rpc: &mut StudioRpc, batch: &[BatchEntry]) -> Result<BatchResult> {
    rpc.apply_batch(batch)
}

struct Place {
    name: String,
    place_id: u64,
    port: u16,
    /// A named error that keeps this place's server from running.
    blocked: Option<String>,
    /// Blocks that never clear (two places sharing a port).
    permanent: bool,
    blocked_at: Option<Instant>,
    child: Option<LspChild>,
    generation: u64,
    binary_hash: String,
    docs: Docs,
    cache: SourceCache,
    studio_id: Option<String>,
    synced: bool,
    /// Whether the last look at the open Studios found the place.
    listed: bool,
    ack: Option<u64>,
    crashes: VecDeque<Instant>,
    /// Instance paths of `HarnessBackup` subtrees from the last diff; their scripts stay closed.
    backups: Vec<String>,
    /// Set when the last sync found the place playing: answers come from the open documents,
    /// the last Edit snapshot.
    play_stale: bool,
    /// The last full read of the place, which rule runs reuse while it plays.
    last_set: Option<SourceSet>,
}

impl Place {
    fn key(&self, broker: &str) -> String {
        format!("{broker}-{}-{}", self.place_id, self.generation)
    }

    fn reset_docs(&mut self) {
        self.docs = Docs::default();
        self.cache = SourceCache::new();
        self.synced = false;
        self.ack = None;
        self.studio_id = None;
        self.play_stale = false;
        self.last_set = None;
    }
}

/// `set` without scripts inside `backups` subtrees.
fn without_backups(mut set: SourceSet, backups: &[String]) -> SourceSet {
    if !backups.is_empty() {
        set.entries.retain(|e| !backups.iter().any(|b| under(&e.instance_path, b)));
    }
    set
}

/// The open documents as a source set, for rule runs while the place plays.
fn docs_set(place_id: u64, docs: &Docs) -> SourceSet {
    SourceSet {
        place_id,
        entries: docs
            .open
            .iter()
            .map(|(path, doc)| crate::source::SourceEntry {
                instance_path: path.clone(),
                class_name: doc.class_name.clone(),
                run_context: None,
                digest: doc.digest.clone(),
                text: Arc::clone(&doc.text),
            })
            .collect(),
    }
}

/// `set` as it was at `baseline`: changed scripts carry their baseline text and scripts added
/// since are left out.
fn baseline_set(set: &SourceSet, baseline: &Baseline) -> SourceSet {
    SourceSet {
        place_id: set.place_id,
        entries: set
            .entries
            .iter()
            .filter_map(|entry| {
                let (digest, text) = baseline.get(&entry.instance_path)?;
                let mut entry = entry.clone();
                entry.digest = digest.clone();
                entry.text = Arc::clone(text);
                Some(entry)
            })
            .collect(),
    }
}

struct Broker {
    id: String,
    /// Project root, for `packages/vendored.json` in rule runs.
    project: PathBuf,
    /// Place names in `places` order, readable while a place is busy.
    names: Vec<String>,
    launch: Launch,
    places: Vec<Arc<Mutex<Place>>>,
    studio: Mutex<Option<StudioRpc>>,
    studio_cmd: Option<String>,
    connections: AtomicUsize,
    last_active: Mutex<Instant>,
    stop: AtomicBool,
    binary: Mutex<(u64, Option<SystemTime>, String)>,
    /// Session baselines for `inspect diff --studio`, by key, then place name. `None` waits for
    /// the place's first successful sync. Held in memory only and lost when the broker exits.
    snapshots: Mutex<BTreeMap<String, BTreeMap<String, Option<Baseline>>>>,
    windows: Mutex<Windows>,
}

/// Each script's digest and text when a baseline was taken.
type Baseline = BTreeMap<String, (String, Arc<str>)>;

const SNAPSHOT_KEYS: usize = 64;
const DIFF_CHARS: usize = 4000;

fn baseline(docs: &Docs) -> Baseline {
    docs.open
        .iter()
        .map(|(path, doc)| (path.clone(), (doc.digest.clone(), Arc::clone(&doc.text))))
        .collect()
}

/// The changed middle of two texts after their common leading and trailing lines, as one hunk
/// with 1-based line numbers, clipped to `DIFF_CHARS`.
fn hunk(before: &str, after: &str) -> Value {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let removed = &a[head..a.len() - tail];
    let added = &b[head..b.len() - tail];
    let mut text = String::new();
    for line in removed {
        text.push_str(&format!("-{line}\n"));
    }
    for line in added {
        text.push_str(&format!("+{line}\n"));
    }
    let total = text.chars().count();
    let clipped: String = text.chars().take(DIFF_CHARS).collect();
    json!({"line": head + 1, "removed": removed.len(), "added": added.len(),
           "diff": clipped, "omitted_chars": total.saturating_sub(DIFF_CHARS)})
}

fn sha256_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    Ok(hex::encode(Sha256::digest(bytes)))
}

fn binary_stamp(path: &Path) -> (u64, Option<SystemTime>) {
    fs::metadata(path)
        .map(|m| (m.len(), m.modified().ok()))
        .unwrap_or((0, None))
}

fn port_held(port: u16) -> Option<String> {
    if TcpListener::bind(("127.0.0.1", port)).is_ok() {
        return None;
    }
    Some(match probe_info(port, Duration::from_millis(300)) {
        Some(info) if info["name"] == "luau-lsp" => format!(
            "port-held: 127.0.0.1:{port} is served by another luau-lsp for PlaceId {} (another broker or a leftover server); stop it, then retry",
            info["placeId"]
        ),
        _ => format!("port-held: 127.0.0.1:{port} is held by another process; free it, then retry"),
    })
}

impl Broker {
    fn start_place(&self, place: &mut Place) {
        place.child = None;
        place.reset_docs();
        if place.permanent {
            return;
        }
        if let Some(error) = port_held(place.port) {
            place.blocked = Some(error);
            place.blocked_at = Some(Instant::now());
            return;
        }
        place.generation += 1;
        let hash = self.binary.lock().unwrap().2.clone();
        match LspChild::start(&self.launch, place.place_id) {
            Ok(child) if child.bind_failed() => {
                place.blocked = Some(format!(
                    "port-held: 127.0.0.1:{} could not be bound by the language server",
                    place.port
                ));
                place.blocked_at = Some(Instant::now());
            }
            Ok(child) => {
                place.child = Some(child);
                place.blocked = None;
                place.blocked_at = None;
                place.binary_hash = hash;
            }
            Err(error) => {
                place.blocked = Some(format!("lsp-start-failed: {error:#}"));
                place.blocked_at = Some(Instant::now());
            }
        }
    }

    /// Restarts crashed servers, servers that lost the plugin's tree, and servers whose binary
    /// changed; retries places blocked by a held port.
    fn tick(&self) {
        let stamp = binary_stamp(&self.launch.binary);
        let current_hash = {
            let mut binary = self.binary.lock().unwrap();
            if (binary.0, binary.1) != stamp {
                if let Ok(hash) = sha256_file(&self.launch.binary) {
                    *binary = (stamp.0, stamp.1, hash);
                }
            }
            binary.2.clone()
        };
        for place in &self.places {
            let Ok(mut place) = place.try_lock() else {
                continue;
            };
            let stale_binary = place.binary_hash != current_hash;
            let alive = place.child.as_mut().map(LspChild::alive);
            let restart = match (alive, place.child.as_ref()) {
                (Some(false), _) => {
                    let now = Instant::now();
                    place.crashes.push_back(now);
                    while place
                        .crashes
                        .front()
                        .is_some_and(|t| now.duration_since(*t) > CRASH_WINDOW)
                    {
                        place.crashes.pop_front();
                    }
                    if place.crashes.len() > CRASH_LIMIT {
                        place.child = None;
                        place.reset_docs();
                        place.blocked = Some(format!(
                            "lsp-crash-loop: the server for {} crashed {} times in 60 s",
                            place.name,
                            place.crashes.len()
                        ));
                        place.blocked_at = Some(now);
                        false
                    } else {
                        true
                    }
                }
                (_, Some(child)) => child.tree_dropped() || stale_binary,
                (_, None) => {
                    !place.permanent
                        && place
                            .blocked_at
                            .is_none_or(|t| t.elapsed() >= RETRY_BLOCKED)
                }
            };
            if restart {
                self.start_place(&mut place);
            }
        }
    }

    fn with_studio<T>(&self, work: impl FnOnce(&mut StudioRpc) -> Result<T>) -> Result<T> {
        let mut slot = self.studio.lock().unwrap();
        if slot.is_none() {
            *slot = Some(StudioRpc::new(self.studio_cmd.as_deref(), STUDIO_SECONDS)?);
        }
        let result = work(slot.as_mut().unwrap());
        if let Err(error) = &result {
            if is_transport_error(error) {
                *slot = None;
            }
        }
        result
    }

    fn place(&self, name: Option<&str>) -> Result<Arc<Mutex<Place>>> {
        let names = &self.names;
        let index = match name {
            Some(name) => names.iter().position(|n| n == name).ok_or_else(|| {
                anyhow!(
                    "unknown-place: {name}; AGENTS.md places are {}",
                    names.join(", ")
                )
            })?,
            None if names.len() == 1 => 0,
            None => bail!(
                "bad-request: name the place; AGENTS.md places are {}",
                names.join(", ")
            ),
        };
        Ok(Arc::clone(&self.places[index]))
    }

    fn status(&self) -> Value {
        let places: Vec<Value> = self
            .places
            .iter()
            .zip(&self.names)
            .map(|(place, name)| {
                // A place busy with a query reports `busy` instead of waiting for it.
                let Ok(mut place) = place.try_lock() else {
                    return json!({"name": name, "state": "busy", "error": null});
                };
                let pid = place.child.as_ref().map(LspChild::pid);
                let running = place.child.as_mut().is_some_and(LspChild::alive);
                json!({
                    "name": place.name,
                    "place_id": place.place_id,
                    "port": place.port,
                    "state": if running { "listening" } else if place.blocked.is_some() { "blocked" } else { "starting" },
                    "error": place.blocked,
                    "pid": pid,
                    "log": place.child.as_ref().map(LspChild::stderr_tail),
                    "documents": place.docs.open.len(),
                    "ambiguous": place.docs.ambiguous.len(),
                })
            })
            .collect();
        json!({"pid": std::process::id(), "workspace": self.launch.root, "places": places})
    }

    fn diff(&self, rpc: &mut StudioRpc, key: &str, ack: Option<u64>, reset: bool) -> Result<Value> {
        let request = json!({"op": "diff", "key": key, "ack": ack, "reset": reset,
                             "budget": DIFF_BUDGET});
        let text = rpc.call_retrying(
            "execute_luau",
            json!({"code": luau_request(SYNC_LUAU, &request), "datamodel_type": "Edit"}),
        )?;
        decode_reply(&text)
    }

    /// Brings the place's documents in step with its open Studio. One diff call when nothing
    /// changed; changed scripts are read in pages.
    fn sync(&self, rpc: &mut StudioRpc, place: &mut Place) -> Result<SyncCounts> {
        let place_id = place.place_id;
        let holds = |s: &Value| {
            s["place_id"].as_u64().or_else(|| s["place_id"].as_str()?.parse().ok()) == Some(place_id)
        };
        let mut studios = rpc.list_studios()?;
        // Studio leaves a place out of its list for a moment while a test closes.
        let deadline = Instant::now() + SETTLE;
        while place.listed && !studios.iter().any(holds) && Instant::now() < deadline {
            std::thread::sleep(SETTLE / 10);
            studios = rpc.list_studios()?;
        }
        let entries: Vec<&Value> = studios.iter().filter(|s| holds(s)).collect();
        place.listed = !entries.is_empty();
        // A playtest's windows share the PlaceId and its Edit data model is not current; answer
        // from the last Edit snapshot.
        if entries.iter().any(|s| s["mode"] == "Play") {
            ensure!(
                place.synced,
                "play-mode: {} is playing and no Edit snapshot is held yet; stop the playtest, then retry",
                place.name
            );
            place.play_stale = true;
            return Ok(SyncCounts::default());
        }
        place.play_stale = false;
        let matching: Vec<String> = entries
            .iter()
            .filter_map(|s| s["id"].as_str().map(str::to_string))
            .collect();
        let studio_id = match matching.as_slice() {
            [] => bail!(
                "place-not-connected: no open Roblox Studio has {} (PlaceId {}); open it in Studio, and the companion plugin connects to 127.0.0.1:{}",
                place.name, place.place_id, place.port
            ),
            [one] => one.clone(),
            _ => bail!(
                "ambiguous-studio: {} Studio windows have {} open; close all but one",
                matching.len(),
                place.name
            ),
        };
        if place.studio_id.as_deref() != Some(studio_id.as_str()) {
            place.synced = false;
            place.studio_id = Some(studio_id.clone());
        }
        rpc.set_target(&studio_id);
        rpc.set_datamodel("Edit");
        let key = place.key(&self.id);
        let mut reply = self.diff(rpc, &key, place.ack, !place.synced)?;
        if reply["missing_key"] == true {
            place.synced = false;
            reply = self.diff(rpc, &key, None, true)?;
        }
        if let Some(found) = reply["place_id"].as_u64() {
            ensure!(
                found == place.place_id,
                "wrong-place: the Studio for {} reports PlaceId {found}",
                place.name
            );
        }
        let gen = reply["gen"]
            .as_u64()
            .ok_or_else(|| anyhow!("lsp-sync-unparseable: diff returned no generation"))?;
        let paths = |key: &str| -> BTreeSet<String> {
            reply[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p.as_str().map(str::to_string))
                .collect()
        };
        place.backups = paths("backups").into_iter().collect();
        let ambiguous = paths("ambiguous");
        let server = place
            .child
            .as_ref()
            .ok_or_else(|| anyhow!("lsp-down: the server for {} is not running", place.name))?;
        let root = self.launch.root.clone();
        let full = reply["reset"] == true || reply["overflow"] == true;
        let counts = if full {
            let read = rpc.read_editor(&Scope::Place, &mut place.cache)?;
            let set = without_backups(read.set, &place.backups);
            let counts = place.docs.reconcile_full(server, &root, &set, ambiguous)?;
            place.docs.drafts = read.drafts;
            place.synced = true;
            counts
        } else {
            let mut counts = SyncCounts::default();
            for path in reply["removed"].as_array().into_iter().flatten() {
                if let Some(path) = path.as_str() {
                    place.docs.close(server, &root, path, &mut counts)?;
                }
            }
            for path in &ambiguous {
                place.docs.close(server, &root, path, &mut counts)?;
            }
            place.docs.ambiguous = ambiguous.clone();
            let mut wanted = paths("added");
            wanted.extend(paths("changed"));
            if !wanted.is_empty() {
                let partial = if wanted.len() > ROOTS_LIMIT {
                    None
                } else {
                    match rpc.read_editor(
                        &Scope::Roots(wanted.iter().cloned().collect()),
                        &mut place.cache,
                    ) {
                        Ok(read) => Some(read.set),
                        Err(error) if is_transport_error(&error) => return Err(error),
                        // A script moved between the diff and the read: read the whole place.
                        Err(_) => None,
                    }
                };
                let more = match partial {
                    Some(set) => place.docs.reconcile_paths(server, &root, &set, &wanted)?,
                    None => {
                        let read = rpc.read_editor(&Scope::Place, &mut place.cache)?;
                        let set = without_backups(read.set, &place.backups);
                        place.docs.reconcile_full(server, &root, &set, ambiguous)?
                    }
                };
                counts.opened += more.opened;
                counts.changed += more.changed;
                counts.closed += more.closed;
            }
            place.docs.drafts = reply["drafts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_str()?.to_string())))
                .collect();
            counts
        };
        place.docs.not_utf8 = paths("not_utf8");
        let Docs { open, drafts, .. } = &mut place.docs;
        drafts.retain(|path, _| open.contains_key(path));
        place.ack = Some(gen);
        let keep: BTreeSet<String> = place.docs.open.values().map(|d| d.digest.clone()).collect();
        place.cache.retain(|d| keep.contains(d));
        Ok(counts)
    }

    /// Starts the place's server when needed and syncs its documents with Studio. A baseline
    /// that waits for this place is filled from the synced documents.
    fn ready(&self, place: &mut Place) -> Result<SyncCounts> {
        let running = place.child.as_mut().is_some_and(LspChild::alive);
        if !running {
            if let Some(error) = &place.blocked {
                bail!("{error}")
            }
            self.start_place(place);
            if let Some(error) = &place.blocked {
                bail!("{error}")
            }
        }
        let counts = self.with_studio(|rpc| self.sync(rpc, place))?;
        let mut snapshots = self.snapshots.lock().unwrap();
        for places in snapshots.values_mut() {
            if let Some(slot @ None) = places.get_mut(&place.name) {
                *slot = Some(baseline(&place.docs));
            }
        }
        Ok(counts)
    }

    /// `snapshot`: records a baseline of every named place (default: all) under `key`. A place
    /// that cannot sync now waits, and its first later sync fills it.
    fn snapshot(&self, request: &Value) -> Result<Value> {
        let key = request["key"]
            .as_str()
            .filter(|k| !k.is_empty() && k.len() <= 160)
            .ok_or_else(|| anyhow!("bad-request: key is required"))?;
        let names: Vec<String> = match request["place"].as_str() {
            Some(name) => vec![self.place(Some(name)).map(|_| name.to_string())?],
            None => self.names.clone(),
        };
        {
            let mut snapshots = self.snapshots.lock().unwrap();
            if !snapshots.contains_key(key) && snapshots.len() >= SNAPSHOT_KEYS {
                let oldest = snapshots.keys().next().cloned().unwrap();
                snapshots.remove(&oldest);
            }
            let places = snapshots.entry(key.to_string()).or_default();
            for name in &names {
                places.insert(name.clone(), None);
            }
        }
        let mut out = Vec::new();
        for name in names {
            let place = self.place(Some(&name))?;
            let mut place = place.lock().unwrap();
            let row = match self.ready(&mut place) {
                Ok(_) => json!({"place": name, "status": "taken",
                                "scripts": place.docs.open.len()}),
                Err(error) => json!({"place": name, "status": "pending",
                                     "reason": format!("{error:#}")}),
            };
            out.push(row);
        }
        Ok(json!({"key": key, "places": out}))
    }

    /// `changes`: syncs one place and compares its scripts with the baseline under `key`.
    fn changes(&self, request: &Value) -> Result<Value> {
        let key = request["key"]
            .as_str()
            .ok_or_else(|| anyhow!("bad-request: key is required"))?;
        let place = self.place(request["place"].as_str())?;
        let mut place = place.lock().unwrap();
        let name = place.name.clone();
        let known = self
            .snapshots
            .lock()
            .unwrap()
            .get(key)
            .is_some_and(|p| p.contains_key(&name));
        if !known {
            bail!("no-baseline: no snapshot for {name} under {key}; run `harness coord begin` or start a session first")
        }
        let pending = self.snapshots.lock().unwrap()[key][&name].is_none();
        self.ready(&mut place)?;
        let snapshots = self.snapshots.lock().unwrap();
        let before = snapshots[key][&name].as_ref().expect("filled by ready");
        let now = baseline(&place.docs);
        let mut items = Vec::new();
        for (path, (digest, text)) in &now {
            match before.get(path) {
                Some((old, _)) if old == digest => {}
                Some((old, old_text)) => items.push(json!({"path": path, "state": "changed",
                    "before": old, "after": digest, "hunk": hunk(old_text, text)})),
                None => items.push(json!({"path": path, "state": "added", "after": digest,
                    "hunk": hunk("", text)})),
            }
        }
        for (path, (old, _)) in before {
            if !now.contains_key(path) {
                items.push(json!({"path": path, "state": "removed", "before": old}));
            }
        }
        let mut out = json!({"key": key, "place": name, "place_id": place.place_id,
                             "baseline": if pending { "taken-now" } else { "held" },
                             "scripts": now.len(), "changed": items.len(), "items": items,
                             "ambiguous": place.docs.ambiguous});
        out.as_object_mut().unwrap().extend(place.docs.notes());
        Ok(out)
    }

    /// The first baseline of `place` held under one of `request.baseline_keys`.
    fn baseline_for(&self, request: &Value, place: &str) -> Option<Baseline> {
        let snapshots = self.snapshots.lock().unwrap();
        request["baseline_keys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(|key| snapshots.get(key)?.get(place)?.clone())
    }

    fn query(&self, request: &Value) -> Result<Value> {
        let tool = request["tool"]
            .as_str()
            .ok_or_else(|| anyhow!("bad-request: tool is required"))?;
        let args = &request["args"];
        match tool {
            "script" => return self.script(args),
            "search" => return self.search(args),
            _ => {}
        }
        let place = self.place(args["place"].as_str())?;
        let mut place = place.lock().unwrap();
        let place = &mut *place;
        let started = Instant::now();
        let counts = self.ready(place)?;
        let sync_ms = started.elapsed().as_millis() as u64;
        let plugin = match probe_info(place.port, Duration::from_millis(300)) {
            Some(info) if info["owned"] == true => "connected",
            Some(_) => "waiting",
            None => "unreachable",
        };
        ensure!(
            !(place.play_stale && tool == "edit" && args["apply"] == true),
            "play-mode: {} is playing; stop the playtest before applying edits",
            place.name
        );
        let baseline = (tool == "diagnostics")
            .then(|| self.baseline_for(args, &place.name))
            .flatten();
        let mut common = json!({
            "place": place.name,
            "plugin": plugin,
            "sync": {"opened": counts.opened, "changed": counts.changed, "closed": counts.closed,
                     "documents": place.docs.open.len(), "ms": sync_ms},
        });
        let fields = common.as_object_mut().unwrap();
        fields.extend(place.docs.notes());
        if place.play_stale {
            fields.insert("stale".into(), json!("play-mode-stale"));
        }
        if plugin != "connected" {
            fields.insert(
                "warning".into(),
                json!(format!(
                    "the companion plugin is not connected to 127.0.0.1:{}; cross-script require types may be missing until it connects",
                    place.port
                )),
            );
        }
        let room = page::PAGE_CHARS.saturating_sub(page::chars(&common));
        let root = self.launch.root.clone();
        let server = place.child.as_ref().unwrap();
        let mut write = |batch: &[BatchEntry]| self.with_studio(|rpc| write_batch(rpc, batch));
        // The Studio lock is free again here: sync released it, and a write takes it anew.
        let mut cx = features::Cx {
            server,
            docs: &mut place.docs,
            root: &root,
            write: &mut write,
            baseline: baseline.as_ref(),
            room,
        };
        let mut result = match tool {
            "layout" => super::layout::list(args, &cx, &self.vendored())?,
            _ => features::run(tool, args, &mut cx)?,
        };
        if let (Some(result), Value::Object(common)) = (result.as_object_mut(), common) {
            result.extend(common);
        }
        Ok(result)
    }

    /// Vendored module paths of the project's harness; none when the list cannot be read.
    fn vendored(&self) -> BTreeMap<String, String> {
        crate::docs::vendored(&self.project).unwrap_or_default()
    }

    /// `search`: syncs the place, then finds text in its open documents, which are the last
    /// Edit snapshot while the place plays.
    fn search(&self, args: &Value) -> Result<Value> {
        let place = self.place(args["place"].as_str())?;
        let mut place = place.lock().unwrap();
        self.ready(&mut place)?;
        let mut head = json!({"place": place.name});
        let fields = head.as_object_mut().unwrap();
        fields.extend(place.docs.notes());
        if place.play_stale {
            fields.insert("stale".into(), json!("play-mode-stale"));
        }
        super::search::run(args, &place.docs, head, &self.vendored())
    }

    /// `script`: syncs the place, then answers `read_script` from the open documents, which are
    /// the last Edit snapshot while the place plays.
    fn script(&self, args: &Value) -> Result<Value> {
        let place = self.place(args["place"].as_str())?;
        let mut place = place.lock().unwrap();
        self.ready(&mut place)?;
        let live = place.studio_id.as_deref().filter(|_| !place.play_stale);
        crate::mcp::scripts::read(args, &place.name, &place.docs, live)
    }

    /// `rules`: syncs the place, reads its editor text through the place's digest cache (only
    /// texts not held are fetched), resolves the requested paths and runs the rule families on
    /// them. `source` names the scripts read as drafts and those left out. With a held baseline
    /// under `baseline_keys`, each finding is marked new or old.
    fn rules(&self, request: &Value) -> Result<Value> {
        let strings = |key: &str| -> Vec<String> {
            request[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        };
        let specs = strings("paths");
        ensure!(!specs.is_empty(), "bad-request: paths is required");
        let families = strings("families");
        let place = self.place(request["place"].as_str())?;
        let mut place = place.lock().unwrap();
        let place = &mut *place;
        let started = Instant::now();
        self.ready(place)?;
        let set = if place.play_stale {
            place
                .last_set
                .clone()
                .unwrap_or_else(|| docs_set(place.place_id, &place.docs))
        } else {
            let read = self.with_studio(|rpc| rpc.read_editor(&Scope::Place, &mut place.cache))?;
            let set = without_backups(read.set, &place.backups);
            place.last_set = Some(set.clone());
            set
        };
        let read_ms = started.elapsed().as_millis() as u64;
        let strict = request["loose_dots"] != true;
        let (paths, mut missing) =
            crate::checks::studio::resolve_specs(&set, &specs, &place.backups, strict);
        for row in &mut missing {
            let spec = super::paths::parse_spec(row["spec"].as_str().unwrap_or(""));
            let left_out = place.docs.not_utf8.iter().map(String::as_str);
            let named = spec.and_then(|spec| super::paths::resolve_with(&spec, left_out, strict));
            if let Err(error) = named.and_then(|path| place.docs.script(&path).map(|_| ())) {
                if error.to_string().starts_with("not-utf8:") {
                    row["reason"] = json!(format!("{error:#}"));
                }
            }
        }
        let mut report = crate::checks::studio::rule_report(&self.project, &set, &paths, &families)?;
        let baseline = self.baseline_for(request, &place.name);
        let old = match &baseline {
            Some(baseline) => {
                let before = baseline_set(&set, baseline);
                let unchanged = before.entries.len() == set.entries.len()
                    && before.entries.iter().zip(&set.entries).all(|(a, b)| a.digest == b.digest);
                if unchanged {
                    Some((report.clone(), before))
                } else {
                    let kept: Vec<String> =
                        paths.iter().filter(|p| before.get(p).is_some()).cloned().collect();
                    let old = crate::checks::studio::rule_report(
                        &self.project,
                        &before,
                        &kept,
                        &families,
                    )?;
                    Some((old, before))
                }
            }
            None => None,
        };
        report["baseline"] = crate::checks::studio::mark_findings(
            &mut report,
            &set,
            old.as_ref().map(|(r, s)| (r, s)),
        );
        report["resolved"] = json!(paths);
        report["missing"] = json!(missing);
        report["source"] = json!({"read": "broker", "scripts": set.entries.len(), "ms": read_ms});
        report["source"].as_object_mut().unwrap().extend(place.docs.notes());
        if place.play_stale {
            report["stale"] = json!("play-mode-stale");
        }
        // Keep every text of the place so the next run fetches only changed scripts.
        let keep: BTreeSet<String> = set.entries.iter().map(|e| e.digest.clone()).collect();
        place.cache.retain(|d| keep.contains(d));
        Ok(report)
    }

    /// `resolve`: syncs the place and resolves `paths` against its scripts and their
    /// ancestors. Exact paths pass through with `exists`; dot paths must match one path.
    fn resolve(&self, request: &Value) -> Result<Value> {
        let place = self.place(request["place"].as_str())?;
        let mut place = place.lock().unwrap();
        let place = &mut *place;
        self.ready(place)?;
        let known = super::paths::with_ancestors(
            place
                .docs
                .paths()
                .chain(place.backups.iter().map(String::as_str)),
        );
        let rows: Vec<Value> = request["paths"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|spec| {
                let parsed = super::paths::parse_spec(spec);
                match parsed {
                    Ok(super::paths::PathSpec::Exact(path)) => {
                        json!({"spec": spec, "path": path, "exists": known.contains(&path)})
                    }
                    Ok(dotted) => match super::paths::resolve(&dotted, known.iter().map(String::as_str)) {
                        Ok(path) => json!({"spec": spec, "path": path, "exists": true}),
                        Err(error) => json!({"spec": spec, "error": format!("{error:#}")}),
                    },
                    Err(error) => json!({"spec": spec, "error": format!("{error:#}")}),
                }
            })
            .collect();
        let mut out = json!({"place": place.name, "paths": rows});
        if place.play_stale {
            out["stale"] = json!("play-mode-stale");
        }
        Ok(out)
    }

    /// `windows`: the living Studio windows with their tags. With `tag`, `ended` tells whether
    /// that tag named a window that is gone.
    fn windows(&self, request: &Value) -> Result<Value> {
        let mut windows = self.windows.lock().unwrap();
        windows.refresh(|job| {
            self.with_studio(|rpc| {
                rpc.set_timeout(windows::CALL);
                let done = job(rpc);
                rpc.set_timeout(Duration::from_secs(STUDIO_SECONDS));
                done
            })
        })?;
        let mut report = windows.report();
        if let Some(tag) = request["tag"].as_str() {
            report["ended"] = json!(windows.ended(tag));
        }
        Ok(report)
    }

    fn handle(&self, line: &str, stream: &mut UnixStream) -> Result<bool> {
        let request: Value = serde_json::from_str(line).map_err(|e| anyhow!("bad-request: {e}"))?;
        let reply = match request["op"].as_str() {
            Some("ping") => Ok(json!({"pid": std::process::id()})),
            Some("attach") => Ok(json!({"attached": true})),
            Some("status") => Ok(self.status()),
            Some("query") => self.query(&request),
            Some("snapshot") => self.snapshot(&request),
            Some("changes") => self.changes(&request),
            Some("rules") => self.rules(&request),
            Some("resolve") => self.resolve(&request),
            Some("windows") => self.windows(&request),
            Some("stop") => {
                self.stop.store(true, Ordering::SeqCst);
                Ok(json!({"stopping": true}))
            }
            other => Err(anyhow!("bad-request: unknown op {other:?}")),
        };
        let message = match reply {
            Ok(result) => json!({"ok": true, "result": result}),
            Err(error) => json!({"ok": false, "error": format!("{error:#}")}),
        };
        writeln!(stream, "{message}")?;
        stream.flush()?;
        Ok(request["op"] == "stop")
    }

    fn connection(self: &Arc<Self>, stream: UnixStream) {
        self.connections.fetch_add(1, Ordering::SeqCst);
        *self.last_active.lock().unwrap() = Instant::now();
        let Ok(mut writer) = stream.try_clone() else {
            self.connections.fetch_sub(1, Ordering::SeqCst);
            return;
        };
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            *self.last_active.lock().unwrap() = Instant::now();
            match self.handle(&line, &mut writer) {
                Ok(true) | Err(_) => break,
                Ok(false) => {}
            }
        }
        *self.last_active.lock().unwrap() = Instant::now();
        self.connections.fetch_sub(1, Ordering::SeqCst);
    }
}

fn read_places(project: &Path) -> Result<BTreeMap<String, u64>> {
    let places = crate::studio::read_places_block(&project.join("AGENTS.md"))?;
    ensure!(
        !places.is_empty(),
        "no-places: AGENTS.md has no `## places` block; map places with `harness studio map <Name>`"
    );
    Ok(places)
}

fn private_root() -> Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new().prefix("harness-lsp-").tempdir()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}

/// Runs the broker until `stop` or until it has had no client for `idle`.
pub fn serve(options: Options) -> Result<i32> {
    let files = BrokerFiles::new(&options.home, &options.project)?;
    fs::create_dir_all(&files.dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&files.lock)?;
    if lock.try_lock_exclusive().is_err() {
        println!(
            "lsp|RUNNING|another broker serves {}",
            options.project.display()
        );
        return Ok(0);
    }
    let places = read_places(&options.project)?;
    let binary = crate::session_start::global_lsp_path(&options.home);
    ensure!(
        binary.is_file(),
        "lsp-absent: {} is missing; run `harness hook session-start`",
        binary.display()
    );
    let workspace = private_root()?;
    let root = workspace.path().canonicalize()?;
    let hash = sha256_file(&binary)?;
    let stamp = binary_stamp(&binary);
    let mut by_port: BTreeMap<u16, Vec<String>> = BTreeMap::new();
    for (name, id) in &places {
        by_port.entry(port_for(*id)).or_default().push(name.clone());
    }
    let broker = Arc::new(Broker {
        id: uuid::Uuid::new_v4().simple().to_string()[..12].to_string(),
        project: options.project.clone(),
        names: places.keys().cloned().collect(),
        launch: Launch {
            binary,
            tools: crate::gates::harness_root().join("tools"),
            root,
        },
        places: places
            .iter()
            .map(|(name, id)| {
                let port = port_for(*id);
                let sharing = &by_port[&port];
                let conflict = (sharing.len() > 1).then(|| {
                    format!(
                        "port-conflict: places {} share 127.0.0.1:{port} (20000 + PlaceId % 12768); only one can have a server",
                        sharing.join(" and ")
                    )
                });
                Arc::new(Mutex::new(Place {
                    name: name.clone(),
                    place_id: *id,
                    port,
                    permanent: conflict.is_some(),
                    blocked: conflict,
                    blocked_at: None,
                    child: None,
                    generation: 0,
                    binary_hash: hash.clone(),
                    docs: Docs::default(),
                    cache: SourceCache::new(),
                    studio_id: None,
                    synced: false,
                    listed: false,
                    ack: None,
                    crashes: VecDeque::new(),
                    backups: Vec::new(),
                    play_stale: false,
                    last_set: None,
                }))
            })
            .collect(),
        studio: Mutex::new(None),
        studio_cmd: options.studio_cmd.clone(),
        connections: AtomicUsize::new(0),
        last_active: Mutex::new(Instant::now()),
        stop: AtomicBool::new(false),
        binary: Mutex::new((stamp.0, stamp.1, hash)),
        snapshots: Mutex::new(BTreeMap::new()),
        windows: Mutex::new(Windows::new(
            options.ps_cmd.as_deref(),
            options.net_cmd.as_deref(),
            places.iter().map(|(name, id)| (*id, name.clone())).collect(),
        )?),
    });
    // Start every server (each warms its workspace) before clients can connect.
    std::thread::scope(|scope| {
        for place in &broker.places {
            let broker = &broker;
            scope.spawn(move || {
                let mut place = place.lock().unwrap();
                broker.start_place(&mut place);
            });
        }
    });
    let _ = fs::remove_file(&files.socket);
    let listener = UnixListener::bind(&files.socket).map_err(|e| {
        anyhow!(
            "lsp-socket: cannot bind {} ({e}); socket paths must stay under 104 bytes",
            files.socket.display()
        )
    })?;
    fs::write(&files.pid, std::process::id().to_string())?;
    {
        let broker = Arc::clone(&broker);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let broker = Arc::clone(&broker);
                std::thread::spawn(move || broker.connection(stream));
            }
        });
    }
    let mut last_tick = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        if broker.stop.load(Ordering::SeqCst) {
            break;
        }
        let idle = broker.connections.load(Ordering::SeqCst) == 0
            && broker.last_active.lock().unwrap().elapsed() >= options.idle;
        if idle {
            break;
        }
        if last_tick.elapsed() >= Duration::from_secs(1) {
            broker.tick();
            last_tick = Instant::now();
        }
    }
    // Remove the socket first so no new client reaches a broker that is going away.
    let _ = fs::remove_file(&files.socket);
    let _ = fs::remove_file(&files.pid);
    for place in &broker.places {
        let mut place = place.lock().unwrap();
        place.child = None;
    }
    if let Ok(mut studio) = broker.studio.lock() {
        studio.take();
    }
    workspace.close()?;
    drop(lock);
    Ok(0)
}
