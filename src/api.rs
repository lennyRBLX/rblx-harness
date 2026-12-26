//! Looks up Roblox API access, member docs and engine behavior in the local API dump and Creator Docs.
use anyhow::Result;
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{LazyLock, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

mod held;

const DUMP_URL: &str =
    "https://raw.githubusercontent.com/MaximumADHD/Roblox-Client-Tracker/roblox/API-Dump.json";
/// The age that makes a sync stale when the synced or installed Studio release is unknown.
const STALE_SECONDS: f64 = 7.0 * 86400.0;

/// Each verb's usage and an example; `harness api --help` lists them.
pub(crate) const USAGE: &[&str] = &[
    "harness api access <Class|Class.Member>... [--json]\n      e.g. harness api access Humanoid.Health",
    "harness api inventory <Class> [--json]\n      e.g. harness api inventory Stats",
    "harness api behavior <name|topic|words>... [--json]\n      e.g. harness api behavior Humanoid.Move RunService.PostSimulation",
    "harness api batch <access|inventory|behavior> <query>... [--json]\n      e.g. harness api batch access Humanoid.Health access Camera behavior physics",
    "harness api doc <Class.Member|Class|page[#heading]>...\n      e.g. harness api doc Humanoid.MoveTo task.wait",
    "harness api docs <text>\n      e.g. harness api docs network ownership",
    "harness api find <word>...\n      e.g. harness api find health",
    "harness api enum <Enum>\n      e.g. harness api enum HumanoidStateType",
    "harness api class <Class> [--all]\n      e.g. harness api class Humanoid",
    "harness api --sync",
    "harness api --emit-globals",
    "harness api --check-overlay",
];

/// What a verb answers and the rows it prints.
fn detail(verb: &str) -> &'static str {
    match verb {
        "access" => "One member, or a class with its ancestors. Takes Class, Class.Member, Class:Member or\nClass Member, several at once; inherited members count.\nMember row: member|type|security|thread safety|tags|notes\nClass row:  class|ancestors|tags|notes\nRule row:   rule|reference line|what the harness references say of it\n\"denied in game code\" is certain. A security of None or unknown is not proof of permission.\nReadSafe allows parallel reads, not writes.\n--json prints the full records.",
        "inventory" => "Every property of a class, inherited and restricted ones included.\nRow: member|type|security|thread safety|tags|notes\n--json prints the full records.",
        "behavior" => "What the harness holds on engine behavior, by class, member, bare member name, topic, record\nID or plain words: measured house notes, reviewed records and lines of the skill references.\nRun it before you measure the engine. Several members go in one call.\nRow: house|member|note, record|fact with what to do, the context and the evidence, or\nrule|reference line|text.\nA miss lists the topics, the harness entries that hold the words, each with the lookup that\nprints it, and the closest docs passages.\n--json prints the full records.",
        "batch" => "Several access, inventory and behavior lookups in one reply. Each query runs up to the next\nverb. With --json, shared evidence appears once: resolve $ref through shared, then apply any\nsibling fields.",
        "doc" => "The docs text of each named member, class, datatype, library or enum item, or a docs page.\nA class or member starts with what the harness holds on it: house, see and rule rows.\nA page over 20 KB prints its members or headings with their lines.",
        "docs" => "Passages of the Creator Docs that hold every word, best first. When none does, the ones\nwith the rarest words.\nRow: page:line|heading or member|text",
        "find" => "Classes, members, enums and enum items whose name holds every word.\nRow: name|kind|tags and security",
        "enum" => "An enum's items.\nRow: item|value|tags|summary",
        "class" => "A class's own members. --all adds the ones game code cannot read.\nRow: member|type|security|thread safety|tags|notes",
        "--sync" => "Refresh the API dump and Creator Docs over the network.",
        "--emit-globals" => "Write the API globals cache for style checks.",
        "--check-overlay" => "List house notes whose class or member left the dump; exits 2 when one did.",
        _ => "",
    }
}

fn verb_help(verb: &str) -> Option<String> {
    let usage = USAGE
        .iter()
        .find(|line| line.split_whitespace().nth(2) == Some(verb))?;
    Some(format!(
        "Usage:\n  {usage}\n\n{}\n\nExit 2: nothing matched, or bad arguments. Exit 3: the local cache is missing.\n",
        detail(verb)
    ))
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => "None".into(),
        _ => v.to_string(),
    }
}
fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}
fn get(v: &Value, k: &str) -> Value {
    v.get(k).cloned().unwrap_or(json!("unknown"))
}
fn nonempty(v: &Value, fallback: &str) -> Value {
    if v.is_null() || v.as_str() == Some("") || v.as_array().is_some_and(|a| a.is_empty()) {
        json!(fallback)
    } else {
        v.clone()
    }
}
fn field(x: &str) -> &str {
    if x.is_empty() {
        "void"
    } else {
        x
    }
}
fn sha(path: &Path) -> String {
    fs::read(path)
        .map(|b| format!("{:x}", Sha256::digest(b)))
        .unwrap_or_else(|_| "unknown".into())
}
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}
fn line(v: &Value) -> String {
    static LINK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"`?(?:Class|Enum|Datatype|Library|Global)\.([A-Za-z0-9_.:()]+?)(?:\|([^`]+?))?`",
        )
        .unwrap()
    });
    let a = LINK.replace_all(text(v), |c: &regex::Captures| {
        c.get(2)
            .unwrap_or_else(|| c.get(1).unwrap())
            .as_str()
            .to_owned()
    });
    a.replace('`', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('|', "/")
}
/// A string list as one comma-separated cell.
fn joined(v: &Value) -> String {
    arr(v)
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(",")
}
fn contains(v: &Value, t: &str) -> bool {
    arr(v).iter().any(|x| x.as_str() == Some(t))
}
fn yaml(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_yaml::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null)
}
fn json_file(path: &Path) -> Value {
    fs::read(path)
        .ok()
        .and_then(|s| serde_json::from_slice(&s).ok())
        .unwrap_or(Value::Null)
}
fn atomic_json(path: &Path, v: &Value) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, format!("{}\n", serde_json::to_string(v)?))?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    Ok(())
}
struct Corpus {
    cache: PathBuf,
    root: PathBuf,
    content: PathBuf,
    engine: PathBuf,
    dump: Value,
    behavior: Value,
    overlay: HashMap<String, String>,
    /// The lines of the skill references, read on first use.
    rules: OnceLock<Vec<held::Rule>>,
}
impl Corpus {
    fn new() -> Self {
        let cache = dirs::home_dir().unwrap_or_default().join(".cache/harness");
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let content = cache.join("creator-docs/content/en-us");
        let engine = content.join("reference/engine");
        let dump = json_file(&cache.join("API-Dump.json"));
        let behavior = json_file(&root.join("tools/api_dump/behavior.json"));
        let overlay = fs::read_to_string(root.join("tools/api_dump/house_overlay.txt"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let l = l.trim();
                if l.starts_with('#') {
                    None
                } else {
                    l.split_once('|')
                        .map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned()))
                }
            })
            .collect();
        Self {
            cache,
            root,
            content,
            engine,
            dump,
            behavior,
            overlay,
            rules: OnceLock::new(),
        }
    }
    fn need_dump(&self) -> bool {
        if !self.cache.join("API-Dump.json").exists() {
            println!("ENV|api-dump-absent|harness api --sync");
            false
        } else {
            true
        }
    }
    fn need_docs(&self) -> bool {
        if !self.engine.is_dir() {
            println!("ENV|creator-docs-absent|harness api --sync");
            false
        } else {
            true
        }
    }
    fn classes(&self) -> &[Value] {
        arr(&self.dump["Classes"])
    }
    fn class(&self, name: &str) -> Option<&Value> {
        self.classes().iter().find(|c| text(&c["Name"]) == name)
    }
    fn chain(&self, name: &str) -> Vec<String> {
        let mut out = vec![name.to_owned()];
        let mut seen = HashSet::new();
        seen.insert(name.to_owned());
        let mut cur = name;
        while let Some(c) = self.class(cur) {
            let sup = text(&c["Superclass"]);
            if sup.is_empty() || sup == "<<<ROOT>>>" || !seen.insert(sup.to_owned()) {
                break;
            }
            out.push(sup.to_owned());
            cur = text(&c["Superclass"]);
        }
        out
    }
    fn y(&self, kind: &str, name: &str) -> Value {
        yaml(&self.engine.join(kind).join(format!("{name}.yaml")))
    }
    fn members(y: &Value) -> HashMap<String, Value> {
        let mut m = HashMap::new();
        for k in ["properties", "methods", "events", "callbacks"] {
            for v in arr(&y[k]) {
                let name = text(&v["name"]).rsplit(['.', ':']).next().unwrap_or("");
                if !name.is_empty() {
                    m.insert(name.to_owned(), v.clone());
                }
            }
        }
        m
    }
    fn rev(&self) -> String {
        Command::new("git")
            .args([
                "-C",
                self.cache.join("creator-docs").to_string_lossy().as_ref(),
                "rev-parse",
                "HEAD",
            ])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_else(|| "unknown".into())
    }
    /// The corpus revisions, the sync date and whether the sync still matches the installed
    /// Studio. The dump carries no Studio version, so the one the docs carry stands for both
    /// while the last sync's hashes still match.
    fn provenance(&self) -> Value {
        let hash = sha(&self.cache.join("API-Dump.json"));
        let rev = self.rev();
        let m = json_file(&self.cache.join("corpus-refresh.json"));
        let matched =
            if m.get("api_dump_sha256").is_none() || m.get("creator_docs_revision").is_none() {
                "unknown"
            } else if m["api_dump_sha256"] == hash && m["creator_docs_revision"] == rev {
                "match"
            } else {
                "mismatch"
            };
        let build = fs::read_to_string(self.engine.join("STUDIO_VERSION")).unwrap_or_default();
        let installed = installed_studio();
        let synced_at = m["refreshed_at"].as_f64();
        let synced = (matched == "match").then_some(build.as_str());
        let (freshness, basis) = match (
            synced.and_then(release),
            installed.as_deref().and_then(release),
        ) {
            (Some(a), Some(b)) if a == b => (
                "fresh",
                format!("Studio release {b} is installed and synced"),
            ),
            (Some(a), Some(b)) => (
                "stale",
                format!("Studio release {b} is installed, {a} was synced"),
            ),
            _ => match synced_at.map(|t| now() - t) {
                Some(age) if age >= STALE_SECONDS => {
                    ("stale", "the sync is over 7 days old".to_owned())
                }
                Some(age) if age >= -300.0 => ("fresh", "the sync is under 7 days old".to_owned()),
                _ => ("unknown", "no sync date".to_owned()),
            },
        };
        let synced_on = synced_at
            .and_then(|t| chrono::DateTime::from_timestamp(t as i64, 0))
            .map_or("unknown".to_owned(), |t| t.format("%Y-%m-%d").to_string());
        json!({"api_dump_sha256":hash,"creator_docs_revision":rev,"api_dump_url":DUMP_URL,"api_dump_schema_version":get(&self.dump,"Version"),"refreshed_at":get(&m,"refreshed_at"),"synced_on":synced_on,"cache_manifest_match":matched,"engine_build":"unknown","studio_build":installed.as_deref().unwrap_or("unknown"),"mcp_version":"unknown","engine_docs_alignment":"unknown","creator_docs_engine_version":if build.trim().is_empty(){"unknown"}else{build.trim()},"freshness":freshness,"freshness_basis":basis})
    }
    fn description(&self, cls: &str, entry: &Value) -> Value {
        let path = format!("reference/engine/classes/{cls}.yaml");
        let present = entry.as_object().is_some_and(|o| !o.is_empty());
        let mut metadata = serde_json::Map::new();
        for key in ["security", "capabilities", "tags", "thread_safety"] {
            if let Some(x) = entry.get(key) {
                metadata.insert(key.into(), x.clone());
            }
        }
        json!({"status":if present {"available"} else {"missing"},"path":path,"sha256":sha(&self.content.join(&path)),"summary":nonempty(&entry["summary"],"unknown"),"description":nonempty(&entry["description"],"unknown"),"deprecation_message":nonempty(&entry["deprecation_message"],if present {"none"} else {"unknown"}),"source_route":format!("harness api doc {path}"),"metadata":metadata})
    }
    fn behavior_rows(&self, query: &str, p: &Value) -> Vec<Value> {
        arr(&self.behavior["records"])
            .iter()
            .filter(|r| {
                text(&r["id"]) == query
                    || contains(&r["topics"], query)
                    || contains(&r["apis"], query)
            })
            .map(|r| self.behavior_evidence(r, p))
            .collect()
    }
    fn behavior_evidence(&self, row: &Value, p: &Value) -> Value {
        let mut out = row.clone();
        let reviewed = text(&row["creator_docs_revision"]);
        let rev = text(&p["creator_docs_revision"]);
        let mut status = if reviewed.is_empty() || rev == "unknown" {
            "unknown"
        } else if reviewed == rev {
            "reviewed"
        } else {
            "recheck-required"
        };
        let mut checks = Vec::new();
        for (key, root) in [("sources", &self.content), ("project_sources", &self.root)] {
            for source in arr(&row[key]) {
                let path = text(&source["path"]);
                let actual = sha(&root.join(path));
                let expected = text(&source["sha256"]);
                let state = if actual == "unknown" {
                    "missing"
                } else if key == "sources" && (expected.is_empty() || expected == "unknown") {
                    "unknown"
                } else if expected == actual {
                    "match"
                } else {
                    "mismatch"
                };
                if state == "missing" || state == "mismatch" {
                    status = "recheck-required";
                }
                checks.push(json!({"path":path,"status":state}));
            }
        }
        if row
            .get("api_dump_sha256")
            .is_some_and(|v| !text(v).is_empty() && v != &p["api_dump_sha256"])
            || p["freshness"] == "stale"
        {
            status = "recheck-required";
        }
        let evidence = if status == "reviewed"
            && !checks.is_empty()
            && checks.iter().all(|c| c["status"] == "match")
        {
            "current"
        } else if status == "reviewed" {
            "unknown"
        } else {
            status
        };
        out["revision_status"] = json!(status);
        out["source_checks"] = json!(checks);
        out["evidence_status"] = json!(evidence);
        out
    }
    /// The record of one member with every restriction, context, document and behavior record.
    fn access_member(
        &self,
        requested: &str,
        declaring: &str,
        m: &Value,
        p: &Value,
        detailed: bool,
    ) -> Value {
        let name = text(&m["Name"]);
        let kind = text(&m["MemberType"]);
        let key = format!("{declaring}.{name}");
        let behavior = self.behavior_rows(&key, p);
        let mut ops = serde_json::Map::new();
        for op in operations(m) {
            let mut contexts = serde_json::Map::new();
            for context in [
                "game-server",
                "game-client",
                "studio-plugin",
                "command-bar",
                "mcp-edit",
                "mcp-server",
                "mcp-client",
            ] {
                contexts.insert(
                    context.into(),
                    json!(
                        if !op.denied_by.is_empty() && context.starts_with("game-") {
                            "denied"
                        } else {
                            "unknown"
                        }
                    ),
                );
            }
            ops.insert(op.name.into(),json!({"security":op.security,"capabilities":op.capabilities,"contexts":contexts,"ordinary_game_denial_basis":op.denied_by}));
        }
        let mut runtime = json!({"edit_configuration":"unknown","runtime_assignment":"unknown","effective_when":"unknown","replication":"unknown","persistence":"unknown"});
        for b in &behavior {
            if b["evidence_status"] == "current" && b["status"] == "documented" {
                if let Some(map) = b["runtime"][&key].as_object() {
                    for (k, v) in map {
                        runtime[k] = v.clone();
                    }
                }
            }
        }
        let mut out = json!({"record":"access","requested_class":requested,"declaring_class":declaring,"member":name,"kind":kind,"operations":ops,"tags":get(m,"Tags"),"thread_safety":get(m,"ThreadSafety"),"serialization":get(m,"Serialization"),"simulation_access":get(m,"SimulationAccess"),"runtime":runtime,"behavior_routes":routes(&behavior)});
        if contains(&m["Tags"], "NotReplicated") {
            out["notes"] = json!([NOT_REPLICATED_NOTE]);
        }
        if let Some(house) = self.house(declaring, name) {
            out["house"] = json!(house);
        }
        if detailed {
            let docs = self.description(
                declaring,
                Self::members(&self.y("classes", declaring))
                    .get(name)
                    .unwrap_or(&Value::Null),
            );
            let differences = metadata_differences(&docs["metadata"], m);
            out["api_dump_member"] = m.clone();
            out["documentation"] = docs;
            out["behavior"] = json!(behavior);
            out["metadata_differences"] = json!(differences);
        }
        out
    }
    /// The house note on a class member.
    fn house(&self, class: &str, member: &str) -> Option<&String> {
        self.overlay
            .get(&format!("{class}:{member}"))
            .or_else(|| self.overlay.get(&format!("{class}.{member}")))
    }
    /// The short record of one member: type, security per operation, tags, thread safety,
    /// parameters and notes. `documented` is the member's Creator Docs entry.
    fn short_member(
        &self,
        requested: &str,
        declaring: &str,
        m: &Value,
        documented: &Value,
        p: &Value,
    ) -> Value {
        let name = text(&m["Name"]);
        let mut operation = serde_json::Map::new();
        for op in operations(m) {
            let denied = !op.denied_by.is_empty();
            let mut row =
                json!({"security":op.security,"game_code":if denied {"denied"} else {"unknown"}});
            if op.capabilities != "unknown" {
                row["capabilities"] = op.capabilities;
            }
            if denied {
                row["denied_by"] = json!(op.denied_by);
            }
            operation.insert(op.name.into(), row);
        }
        let mut out = json!({"record":"access","requested_class":requested,"declaring_class":declaring,"member":name,"kind":text(&m["MemberType"]),"operations":operation,"tags":arr(&m["Tags"]),"thread_safety":get(m,"ThreadSafety")});
        if m["MemberType"] == "Property" {
            out["type"] = json!(render_type(&m["ValueType"]));
        } else {
            out["parameters"] = arr(&m["Parameters"])
                .iter()
                .map(|p| {
                    let mut row = json!({"name":p["Name"],"type":render_type(&p["Type"])});
                    if let Some(default) = p.get("Default") {
                        row["default"] = default.clone();
                    }
                    row
                })
                .collect();
            if m.get("ReturnType").is_some() {
                out["returns"] = json!(return_type(m));
            }
        }
        if let Some(house) = self.house(declaring, name) {
            out["house"] = json!(house);
        }
        let deprecation = text(&documented["deprecation_message"]);
        if !deprecation.is_empty() {
            out["deprecation"] = json!(line(&json!(deprecation)));
        }
        if let Some(unit) = unit_of(documented).filter(|_| m["MemberType"] == "Property") {
            out["unit"] = json!(unit);
        }
        let behavior = routes(&self.behavior_rows(&format!("{declaring}.{name}"), p));
        if !behavior.is_empty() {
            out["behavior_routes"] = json!(behavior);
        }
        let conflicts: Vec<_> = metadata_differences(documented, m)
            .into_iter()
            .filter(|d| d["status"] == "conflict")
            .collect();
        if !conflicts.is_empty() {
            out["metadata_conflicts"] = json!(conflicts);
        }
        out
    }
    /// A class's declared and inherited members, nearest class first, with the declaring class.
    fn inherited(&self, class: &str) -> Vec<(String, &Value)> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for name in self.chain(class) {
            for m in self.class(&name).map_or(&[][..], |c| arr(&c["Members"])) {
                if seen.insert(text(&m["Name"])) {
                    out.push((name.clone(), m));
                }
            }
        }
        out
    }
    /// A member a class declares or inherits, with the declaring class.
    fn member(&self, class: &str, name: &str) -> Option<(String, &Value)> {
        self.inherited(class)
            .into_iter()
            .find(|(_, m)| text(&m["Name"]) == name)
    }
    /// Short records for `members` of a class, a miss for each unknown one, then the source.
    fn member_rows(&self, class: &str, members: &[String], p: &Value) -> Vec<Value> {
        let mut docs = HashMap::new();
        let mut out = Vec::new();
        let known = self.class(class).is_some();
        if !known {
            out.push(no_class(class));
        }
        for member in members.iter().filter(|_| known) {
            out.push(match self.member(class, member) {
                Some((declaring, m)) => {
                    let page = docs
                        .entry(declaring.clone())
                        .or_insert_with(|| Self::members(&self.y("classes", &declaring)));
                    let record = self.short_member(
                        class,
                        &declaring,
                        m,
                        page.get(member.as_str()).unwrap_or(&Value::Null),
                        p,
                    );
                    self.with_rules(record, &declaring, member)
                }
                None => no_member(class, member),
            });
        }
        let mut source = json!({"record":"source"});
        for key in [
            "synced_on",
            "freshness",
            "freshness_basis",
            "api_dump_sha256",
            "creator_docs_revision",
            "cache_manifest_match",
        ] {
            source[key] = p[key].clone();
        }
        if out.iter().any(|r| contains(&r["tags"], "NotReplicated")) {
            source["notes"] = json!([NOT_REPLICATED_NOTE]);
        }
        out.push(source);
        out
    }
    /// The restrictions and documentation of a class and its ancestors.
    fn class_context(&self, requested: &str, p: &Value) -> Value {
        let contexts: Vec<Value> = self
            .chain(requested)
            .iter()
            .filter_map(|n| {
                self.class(n).map(|c| {
                    let mut context = json!({"name":n,"tags":get(c,"Tags"),"security":get(c,"Security"),"capabilities":get(c,"Capabilities"),"documentation":self.description(n,&self.y("classes",n))});
                    if contains(&c["Tags"], "NotReplicated") {
                        context["notes"] = json!([NOT_REPLICATED_NOTE]);
                    }
                    if let Some(house) = self.overlay.get(n) {
                        context["house"] = json!(house);
                    }
                    context
                })
            })
            .collect();
        json!({"record":"class-context","requested_class":requested,"classes":contexts,"sources":p,"assessment_scope":"game contexts mean ordinary game code without elevated identity; unknown requires caller capabilities, class restrictions, execution phase and behavior evidence"})
    }
    /// The class context, then the full record of each member or a miss.
    fn member_context(&self, class: &str, members: &[String], p: &Value) -> Vec<Value> {
        if self.class(class).is_none() {
            return vec![no_class(class)];
        }
        let mut out = vec![self.class_context(class, p)];
        for member in members {
            out.push(match self.member(class, member) {
                Some((declaring, m)) => {
                    let record = self.access_member(class, &declaring, m, p, true);
                    self.with_rules(record, &declaring, member)
                }
                None => no_member(class, member),
            });
        }
        out
    }
    /// The JSON records that answer one lookup.
    fn evidence(&self, lookup: &Lookup, p: &Value) -> Vec<Value> {
        match lookup {
            Lookup::Behavior(query) => {
                let names = self.named(query);
                let mut out: Vec<Value> = self
                    .behavior_on(query, &names, p)
                    .into_iter()
                    .map(|mut r| {
                        r["record"] = json!("behavior");
                        r["provenance"] = p.clone();
                        r
                    })
                    .collect();
                out.extend(self.note_records(&names));
                if out.is_empty() {
                    out.push(self.behavior_miss(query));
                }
                out
            }
            Lookup::Member(class, member) => {
                self.member_rows(class, std::slice::from_ref(member), p)
            }
            Lookup::Class(class) | Lookup::Inventory(class) if self.class(class).is_none() => {
                vec![no_class(class)]
            }
            Lookup::Class(class) => vec![self.class_context(class, p)],
            Lookup::Inventory(class) => {
                let mut docs = HashMap::new();
                let mut out = vec![self.class_context(class, p)];
                for (declaring, m) in self.inherited(class) {
                    if m["MemberType"] != "Property" {
                        continue;
                    }
                    let mut record = self.access_member(class, &declaring, m, p, false);
                    let page = docs
                        .entry(declaring.clone())
                        .or_insert_with(|| Self::members(&self.y("classes", &declaring)));
                    if let Some(unit) = page.get(text(&m["Name"])).and_then(unit_of) {
                        record["unit"] = json!(unit);
                    }
                    out.push(record);
                }
                out
            }
        }
    }
    /// The text rows that answer one lookup, and whether it matched.
    fn rows(&self, lookup: &Lookup, p: &Value) -> (Vec<String>, bool) {
        let mut out = Vec::new();
        match lookup {
            Lookup::Behavior(query) => {
                let names = self.named(query);
                for (class, name) in &names {
                    out.extend(self.house_row(class, name.as_deref()));
                }
                out.extend(self.behavior_on(query, &names, p).iter().map(behavior_row));
                for (class, name) in &names {
                    out.extend(self.rule_rows(class, name.as_deref()));
                    if name.is_none() {
                        out.extend(self.noted_row(class));
                    }
                }
                let mut seen = HashSet::new();
                out.retain(|row| seen.insert(row.clone()));
                if out.is_empty() {
                    let miss = self.behavior_miss(query);
                    out.push(format!(
                        "miss|{query}|no behavior record; topics: {}",
                        joined(&miss["topics"])
                    ));
                    out.extend(arr(&miss["held"]).iter().map(held::held_row));
                    out.extend(arr(&miss["docs"]).iter().map(passage_row));
                    return (out, false);
                }
            }
            Lookup::Member(class, _) | Lookup::Class(class) | Lookup::Inventory(class)
                if self.class(class).is_none() =>
            {
                let miss = no_class(class);
                return (vec![miss_row(&miss)], false);
            }
            Lookup::Member(class, member) => {
                let Some((declaring, m)) = self.member(class, member) else {
                    return (vec![miss_row(&no_member(class, member))], false);
                };
                let page = Self::members(&self.y("classes", &declaring));
                out.push(self.member_row(&declaring, m, &page, false, p));
                out.extend(self.rule_rows(&declaring, Some(member)));
            }
            Lookup::Class(class) => {
                for name in self.chain(class) {
                    out.extend(self.class(&name).map(|c| self.header(c)));
                }
                out.extend(self.rule_rows(class, None));
                out.extend(self.noted_row(class));
            }
            Lookup::Inventory(class) => {
                let mut docs = HashMap::new();
                for (declaring, m) in self.inherited(class) {
                    if m["MemberType"] == "Property" {
                        let page = docs
                            .entry(declaring.clone())
                            .or_insert_with(|| Self::members(&self.y("classes", &declaring)));
                        out.push(self.member_row(&declaring, m, page, false, p));
                    }
                }
            }
        }
        (out, true)
    }
    /// The behavior records for a query and for the API names it stands for, each once.
    fn behavior_on(
        &self,
        query: &str,
        names: &[(String, Option<String>)],
        p: &Value,
    ) -> Vec<Value> {
        let mut out = self.behavior_rows(query, p);
        for (class, member) in names {
            let Some(member) = member else { continue };
            for record in self.behavior_rows(&format!("{class}.{member}"), p) {
                if !out.iter().any(|r| r["id"] == record["id"]) {
                    out.push(record);
                }
            }
        }
        out
    }
    /// The lookups a query asks for. A query that names one thing gives one; otherwise each word
    /// is a name, and a bare word after a class is a member of that class.
    fn lookups(&self, verb: &str, query: &str) -> Result<Vec<Lookup>, String> {
        let whole = Lookup::parse(verb, query);
        let words: Vec<&str> = query
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|word| !word.is_empty())
            .collect();
        let found = whole.as_ref().is_ok_and(|lookup| match lookup {
            Lookup::Class(class) | Lookup::Inventory(class) => self.class(class).is_some(),
            Lookup::Member(class, member) => self.member(class, member).is_some(),
            Lookup::Behavior(query) => self.has_record(query) || !self.named(query).is_empty(),
        });
        let named = |word: &&str| {
            word.contains(['.', ':']) || self.has_record(word) || self.class(word).is_some()
        };
        if words.len() < 2 || found || verb == "behavior" && !words.iter().all(named) {
            return whole.map(|lookup| vec![lookup]);
        }
        let mut names: Vec<String> = Vec::new();
        // The class the next bare words belong to, and whether one has.
        let mut class: Option<(&str, bool)> = None;
        for word in words {
            let bare = verb == "access" && !word.contains(['.', ':']);
            match class {
                Some((owner, _)) if bare && self.class(word).is_none() => {
                    names.push(format!("{owner}.{word}"));
                    class = Some((owner, true));
                }
                _ => {
                    names.extend(
                        class
                            .take()
                            .filter(|(_, used)| !used)
                            .map(|(c, _)| c.to_owned()),
                    );
                    if bare {
                        class = Some((word, false));
                    } else {
                        names.push(word.to_owned());
                    }
                }
            }
        }
        names.extend(class.filter(|(_, used)| !used).map(|(c, _)| c.to_owned()));
        names.iter().map(|name| Lookup::parse(verb, name)).collect()
    }
    /// The topics, the closest harness entries and the closest docs passages for a behavior query
    /// that names nothing the harness holds.
    fn behavior_miss(&self, query: &str) -> Value {
        let mut topics: Vec<&str> = arr(&self.behavior["records"])
            .iter()
            .flat_map(|r| arr(&r["topics"]))
            .filter_map(Value::as_str)
            .collect();
        topics.sort_unstable();
        topics.dedup();
        let mut docs = self.search(query).records();
        docs.truncate(5);
        let held = self.held_records(query);
        json!({"record":"miss","query":query,"topics":topics,"held":held,"docs":docs,"next":"run the lookup a held entry names, name a topic, read a passage with harness api doc, or research the exact context before a probe"})
    }
}

/// One lookup of `access`, `inventory`, `behavior` or `batch`.
enum Lookup {
    Class(String),
    Member(String, String),
    Inventory(String),
    Behavior(String),
}

impl Lookup {
    /// Reads a query in the forms its verb takes; the error names the accepted forms.
    fn parse(verb: &str, query: &str) -> Result<Self, String> {
        match (verb, target(query)) {
            ("behavior", _) => Ok(Self::Behavior(query.to_owned())),
            ("inventory", Some((class, None))) => Ok(Self::Inventory(class)),
            ("access", Some((class, None))) => Ok(Self::Class(class)),
            ("access", Some((class, Some(member)))) => Ok(Self::Member(class, member)),
            ("inventory", _) => Err("inventory takes one Class".into()),
            _ => Err(
                "access takes each name as Class, Class.Member, Class:Member or Class Member"
                    .into(),
            ),
        }
    }
    fn query(&self) -> String {
        match self {
            Self::Member(class, member) => format!("{class}.{member}"),
            Self::Class(query) | Self::Inventory(query) | Self::Behavior(query) => query.clone(),
        }
    }
    fn verb(&self) -> &'static str {
        match self {
            Self::Class(_) | Self::Member(..) => "access",
            Self::Inventory(_) => "inventory",
            Self::Behavior(_) => "behavior",
        }
    }
}

/// A class, or a class and one member, written `Class`, `Class.Member`, `Class:Member` or
/// `Class Member`. Member names may hold spaces.
fn target(query: &str) -> Option<(String, Option<String>)> {
    let re = Regex::new(r"^([A-Za-z_][A-Za-z0-9_]*)(?:(?:[.:]|\s+)([^\s.:()][^.:()]*))?$").unwrap();
    let c = re.captures(query.trim())?;
    Some((c[1].to_owned(), c.get(2).map(|m| m.as_str().to_owned())))
}

/// One operation on a member and what the API dump says keeps ordinary game code from it.
struct Operation {
    name: &'static str,
    security: Value,
    capabilities: Value,
    denied_by: Vec<String>,
}

fn operations(m: &Value) -> Vec<Operation> {
    let names: &[(&str, &str)] = match text(&m["MemberType"]) {
        "Property" => &[("read", "Read"), ("write", "Write")],
        "Event" => &[("connect", "Connect")],
        "Callback" => &[("assign_callback", "Assign_Callback")],
        _ => &[("call", "Call")],
    };
    names
        .iter()
        .map(|(name, title)| {
            let extract = |key: &str| {
                let v = get(m, key);
                if v.is_object() {
                    get(&v, title)
                } else {
                    v
                }
            };
            let security = extract("Security");
            let mut denied_by = Vec::new();
            if contains(&m["Tags"], "NotScriptable") {
                denied_by.push("NotScriptable".to_owned());
            }
            if *name == "write" && contains(&m["Tags"], "ReadOnly") {
                denied_by.push("ReadOnly".to_owned());
            }
            if !security.is_null() && security != "None" && security != "unknown" {
                denied_by.push(format!("requires {}", s(&security)));
            }
            Operation {
                name,
                capabilities: extract("Capabilities"),
                security,
                denied_by,
            }
        })
        .collect()
}

/// The security a member needs, named per operation when they differ.
fn restrictions(m: &Value) -> String {
    let all = operations(m);
    let mut needs: Vec<String> = all
        .iter()
        .filter(|op| op.security != "None" && op.security != "unknown")
        .map(|op| s(&op.security))
        .collect();
    if needs.len() == all.len() {
        needs.dedup();
        if needs.len() == 1 {
            return needs.remove(0);
        }
    }
    all.iter()
        .filter(|op| op.security != "None" && op.security != "unknown")
        .map(|op| format!("{} {}", op.name, s(&op.security)))
        .collect::<Vec<_>>()
        .join(",")
}

/// The commands that print a member's behavior records.
fn routes(behavior: &[Value]) -> Vec<String> {
    behavior
        .iter()
        .map(|b| format!("harness api behavior {}", text(&b["id"])))
        .collect()
}

/// The fields on which a member's Creator Docs entry and the API dump differ.
fn metadata_differences(documented: &Value, m: &Value) -> Vec<Value> {
    let norm = |v: &Value| -> Value {
        if let Some(o) = v.as_object() {
            Value::Object(
                o.iter()
                    .map(|(k, v)| (k.to_lowercase(), v.clone()))
                    .collect(),
            )
        } else {
            v.clone()
        }
    };
    let mut differences = Vec::new();
    for (dk, mk) in [
        ("security", "Security"),
        ("capabilities", "Capabilities"),
        ("tags", "Tags"),
        ("thread_safety", "ThreadSafety"),
    ] {
        if let (Some(d), Some(v)) = (documented.get(dk), m.get(mk)) {
            if norm(d) != norm(v) {
                differences.push(json!({"field":dk,"api_dump":v,"creator_docs":d,"status":if std::mem::discriminant(d)==std::mem::discriminant(v) {"conflict"}else{"different-representation"},"next":"compare source definitions per operation; do not choose permissive evidence"}));
            }
        }
    }
    differences
}

/// The installed Studio's version from its macOS bundle; None where that cannot be read.
fn installed_studio() -> Option<String> {
    let re =
        Regex::new(r"<key>CFBundleShortVersionString</key>\s*<string>([^<]+)</string>").unwrap();
    dirs::home_dir()
        .into_iter()
        .map(|home| home.join("Applications"))
        .chain([PathBuf::from("/Applications")])
        .find_map(|dir| {
            let plist =
                fs::read_to_string(dir.join("RobloxStudio.app/Contents/Info.plist")).ok()?;
            re.captures(&plist).map(|c| c[1].to_owned())
        })
}

/// A Studio version's release, such as `0.751`; later numbers are builds of the same API.
fn release(version: &str) -> Option<String> {
    let re = Regex::new(r"^\s*(\d+\.\d+)\.").unwrap();
    re.captures(version).map(|c| c[1].to_owned())
}

/// Attached to members and classes the API dump tags NotReplicated.
const NOT_REPLICATED_NOTE: &str =
    "NotReplicated is an API dump tag, not proof: some tagged members \
still replicate by another route, and some untagged ones do not. Check house notes and behavior \
routes, or probe across server and client.";

/// The unit a member's Creator Docs summary or description states, such as `kilobytes per
/// second` or `studs`. Member names can mislead; the docs decide.
fn unit_of(entry: &Value) -> Option<String> {
    let text = format!(
        "{} {}",
        entry["summary"].as_str().unwrap_or(""),
        entry["description"].as_str().unwrap_or("")
    );
    let re = Regex::new(
        r"(?i)\b(?:in|as|measured in|expressed in)\s+(?:units of\s+)?(kilobytes per second|kilobits per second|megabytes per second|bytes per second|megabytes|kilobytes|kilobits|bytes|milliseconds|microseconds|seconds|minutes|studs per second squared|studs per second|studs|degrees per second|degrees|radians per second|radians|pixels|hertz|frames per second|percent)\b",
    )
    .unwrap();
    re.captures(&text).map(|c| c[1].to_lowercase())
}

fn evidence_record(mut v: Value) -> Value {
    v["schema"] = json!("roblox-evidence-v1");
    v
}

fn no_class(class: &str) -> Value {
    json!({"record":"miss","query":class,"next":"verify class spelling and corpus revision; harness api find <word> searches classes, members and enums"})
}
fn no_member(class: &str, member: &str) -> Value {
    json!({"record":"miss","query":format!("{class}.{member}"),"next":"verify member spelling and source revisions; no access claim"})
}
fn is_miss(record: &Value) -> bool {
    record["record"] == "miss"
}
fn miss_row(miss: &Value) -> String {
    format!("miss|{}|{}", text(&miss["query"]), text(&miss["next"]))
}

/// Records for members of one class: a short record each and the source, or with `context` the
/// class context and each full record. `api_access` returns them.
pub(crate) fn member_evidence(
    class_name: &str,
    members: &[String],
    context: bool,
) -> Result<Vec<Value>> {
    let identifier = Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$")?;
    anyhow::ensure!(
        identifier.is_match(class_name),
        "class_name must be a Roblox identifier"
    );
    anyhow::ensure!(
        !members.is_empty() && members.len() <= 32,
        "name 1 to 32 members in member or members"
    );
    anyhow::ensure!(
        members.iter().all(|member| !member.trim().is_empty()
            && member.chars().count() <= 256
            && !member.chars().any(char::is_control)),
        "a member must be a nonblank name of up to 256 characters without control characters"
    );
    let corpus = Corpus::new();
    let classes = corpus.classes();
    anyhow::ensure!(
        !classes.is_empty()
            && classes.iter().all(|c| identifier.is_match(text(&c["Name"])) && c["Members"].is_array()),
        "API-Dump.json is unavailable or invalid. Run `harness api --sync` to refresh the local corpus."
    );
    let provenance = corpus.provenance();
    let records = if context {
        corpus.member_context(class_name, members, &provenance)
    } else {
        corpus.member_rows(class_name, members, &provenance)
    };
    Ok(records.into_iter().map(evidence_record).collect())
}
fn reference(
    kind: &str,
    v: Value,
    shared: &mut serde_json::Map<String, Value>,
    ids: &mut HashMap<String, String>,
) -> Value {
    let key = format!("{kind}:{}", v);
    let id = if let Some(id) = ids.get(&key) {
        id.clone()
    } else {
        let id = format!("{kind}-{}", shared.len() + 1);
        ids.insert(key, id.clone());
        shared.insert(id.clone(), v);
        id
    };
    json!({"$ref":id})
}

/// The lookups in `batch` arguments: each verb takes the words up to the next verb.
fn batch_lookups(args: &[String]) -> Option<Vec<(String, String)>> {
    let mut out: Vec<(String, Vec<&str>)> = Vec::new();
    for word in args.iter().flat_map(|a| a.split_whitespace()) {
        if ["access", "inventory", "behavior"].contains(&word) {
            out.push((word.to_owned(), Vec::new()));
        } else {
            out.last_mut()?.1.push(word);
        }
    }
    (!out.is_empty() && out.iter().all(|(_, words)| !words.is_empty())).then(|| {
        out.into_iter()
            .map(|(verb, words)| (verb, words.join(" ")))
            .collect()
    })
}

/// Prints lookups as text rows, then the source once.
fn print_lookups(c: &Corpus, lookups: &[Lookup]) -> i32 {
    let p = c.provenance();
    let mut rows = Vec::new();
    let mut code = 0;
    for lookup in lookups {
        let (found, matched) = c.rows(lookup, &p);
        rows.extend(found);
        if !matched {
            code = 2;
        }
    }
    print_rows(&rows);
    println!("{}", c.source_row(&p));
    code
}

/// Prints rows, and the note on NotReplicated once when a row carries the tag.
fn print_rows(rows: &[String]) {
    for row in rows {
        println!("{row}");
    }
    if rows
        .iter()
        .any(|r| r.split(['|', ',']).any(|cell| cell == "NotReplicated"))
    {
        println!("note|{NOT_REPLICATED_NOTE}");
    }
}

/// Prints one lookup as JSON lines.
fn print_json(c: &Corpus, lookup: &Lookup) -> i32 {
    let records = c.evidence(lookup, &c.provenance());
    let missed = records.iter().any(is_miss);
    for record in records {
        println!("{}", evidence_record(record));
    }
    if missed {
        2
    } else {
        0
    }
}

/// Prints a batch as one JSON document whose shared evidence appears once.
fn print_batch_json(c: &Corpus, lookups: &[Lookup]) -> i32 {
    let p = c.provenance();
    let mut shared = serde_json::Map::new();
    let mut ids = HashMap::new();
    let mut results = Vec::new();
    let mut code = 0;
    for lookup in lookups {
        let mut records = Vec::new();
        for mut record in c.evidence(lookup, &p) {
            if is_miss(&record) {
                code = 2;
            }
            record["schema"] = json!("roblox-evidence-v1");
            match text(&record["record"]) {
                "class-context" => {
                    record["sources"] = reference(
                        "provenance",
                        record["sources"].clone(),
                        &mut shared,
                        &mut ids,
                    );
                    let classes = arr(&record["classes"])
                        .iter()
                        .map(|v| reference("class", v.clone(), &mut shared, &mut ids))
                        .collect::<Vec<_>>();
                    record["classes"] = json!(classes);
                    record = reference("context", record, &mut shared, &mut ids);
                }
                "behavior" => {
                    let source = reference(
                        "provenance",
                        record["provenance"].clone(),
                        &mut shared,
                        &mut ids,
                    );
                    let map = record.as_object_mut().unwrap();
                    map.remove("provenance");
                    map.remove("schema");
                    map.remove("record");
                    record = reference("behavior", record, &mut shared, &mut ids);
                    record["schema"] = json!("roblox-evidence-v1");
                    record["record"] = json!("behavior");
                    record["provenance"] = source;
                }
                "source" => record = reference("source", record, &mut shared, &mut ids),
                _ => {}
            }
            records.push(record);
        }
        results.push(json!({"verb":lookup.verb(),"query":lookup.query(),"records":records}));
    }
    println!(
        "{}",
        json!({"schema":"roblox-evidence-batch-v1","shared":shared,"results":results})
    );
    code
}

fn render_type(v: &Value) -> String {
    if v.is_object() {
        let n = v.get("Name").map(s).unwrap_or_else(|| "void".into());
        if v["Category"] == "Enum" {
            format!("Enum.{n}")
        } else {
            n
        }
    } else {
        s(v)
    }
}
/// The type a function or callback returns; `void` for none.
fn return_type(m: &Value) -> String {
    let rt = &m["ReturnType"];
    let r = match rt.as_array() {
        Some(types) => types.iter().map(render_type).collect::<Vec<_>>().join(", "),
        None if rt.is_null() => String::new(),
        None => render_type(rt),
    };
    if r.is_empty() || r == "null" || r == "()" {
        "void".into()
    } else {
        r
    }
}
fn summary(entry: &Value) -> String {
    let a = line(&entry["summary"]);
    let b = line(&entry["deprecation_message"]);
    if b.is_empty() {
        a
    } else if a.is_empty() {
        b
    } else {
        format!("{a} - {b}")
    }
}

/// A behavior record as text: the fact, what to do, the scope, then the evidence.
fn behavior_row(r: &Value) -> String {
    let mut out = format!("{}|{}", text(&r["id"]), line(&r["fact"]));
    for (label, value) in [
        ("do", &r["action"]),
        ("context", &r["context"]),
        ("except", &r["exceptions"]),
        ("unknown", &r["unknown"]),
        ("tested", &r["tested_behavior"]["rule"]),
        ("test limits", &r["tested_behavior"]["limits"]),
    ] {
        let value = line(value);
        if !value.is_empty() {
            out.push_str(&format!("\n  {label}: {value}"));
        }
    }
    let sources: Vec<&str> = arr(&r["sources"])
        .iter()
        .map(|source| text(&source["path"]))
        .collect();
    out.push_str(&format!(
        "\n  evidence: {}, {}, confidence {}; {}",
        text(&r["status"]),
        text(&r["evidence_status"]),
        line(&r["confidence"]),
        field(&sources.join(", "))
    ));
    out
}

impl Corpus {
    /// The last row of a text reply: the sync date, whether it is stale and the revisions.
    fn source_row(&self, p: &Value) -> String {
        let short = |key: &str| text(&p[key]).chars().take(12).collect::<String>();
        format!(
            "source|synced {}|{}: {}|API dump {}|Creator Docs {} at {}",
            text(&p["synced_on"]),
            text(&p["freshness"]),
            text(&p["freshness_basis"]),
            short("api_dump_sha256"),
            short("creator_docs_revision"),
            self.content.display()
        )
    }
    fn header(&self, c: &Value) -> String {
        let name = text(&c["Name"]);
        let mut notes = summary(&self.y("classes", name));
        if let Some(h) = self.overlay.get(name) {
            if !notes.is_empty() {
                notes.push_str("; ");
            }
            notes.push_str(&format!("house: {}", line(&json!(h))));
        }
        format!(
            "{name}|{}|{}|{}",
            field(&self.chain(name)[1..].join(",")),
            field(&joined(&c["Tags"])),
            field(&notes)
        )
    }
    /// One member as a text row. `page` holds its declaring class's Creator Docs entries.
    fn member_row(
        &self,
        declaring: &str,
        m: &Value,
        page: &HashMap<String, Value>,
        summarize: bool,
        p: &Value,
    ) -> String {
        let name = text(&m["Name"]);
        let entry = page.get(name).unwrap_or(&Value::Null);
        let r = self.short_member(declaring, declaring, m, entry, p);
        let parameters = arr(&r["parameters"])
            .iter()
            .map(|p| {
                let default = p
                    .get("default")
                    .map_or(String::new(), |d| format!(" = {}", s(d)));
                format!("{}: {}{default}", text(&p["name"]), text(&p["type"]))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let (signature, kind) = match text(&r["kind"]) {
            "Property" => (format!("{declaring}.{name}"), text(&r["type"])),
            "Function" => (
                format!("{declaring}:{name}({parameters})"),
                text(&r["returns"]),
            ),
            "Event" => (
                format!("{declaring}.{name}({parameters})"),
                "RBXScriptSignal",
            ),
            _ => (
                format!("{declaring}.{name}({parameters})"),
                text(&r["returns"]),
            ),
        };
        let access = operations(m)
            .iter()
            .map(|op| {
                if op.denied_by.is_empty() {
                    format!("{} {}", op.name, s(&op.security))
                } else {
                    format!(
                        "{} denied in game code ({})",
                        op.name,
                        op.denied_by.join(", ")
                    )
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let mut notes = Vec::new();
        if summarize {
            notes.extend(Some(line(&entry["summary"])).filter(|x| !x.is_empty()));
        }
        for (label, key) in [
            ("deprecated", "deprecation"),
            ("unit", "unit"),
            ("house", "house"),
        ] {
            if let Some(value) = r.get(key) {
                notes.push(format!("{label}: {}", line(value)));
            }
        }
        for route in arr(&r["behavior_routes"]) {
            notes.push(format!("see {}", text(route)));
        }
        for conflict in arr(&r["metadata_conflicts"]) {
            notes.push(format!(
                "the dump and docs differ on {}",
                text(&conflict["field"])
            ));
        }
        format!(
            "{signature}|{}|{access}|{}|{}|{}",
            field(kind),
            field(text(&r["thread_safety"])),
            field(&joined(&r["tags"])),
            field(&notes.join("; "))
        )
    }
    /// Whether game code can read a member, by its read security alone.
    fn visible(m: &Value) -> bool {
        let sec = &m["Security"];
        let read = if sec.is_object() { &sec["Read"] } else { sec };
        read.is_null() || read == "None"
    }
    /// A class's own members; `all` adds the ones game code cannot read.
    fn class_rows(&self, name: &str, all: bool, p: &Value) -> Option<Vec<String>> {
        let c = self.class(name)?;
        let page = Self::members(&self.y("classes", name));
        let mut rows = vec![self.header(c)];
        rows.extend(
            arr(&c["Members"])
                .iter()
                .filter(|m| all || Self::visible(m))
                .map(|m| self.member_row(name, m, &page, true, p)),
        );
        Some(rows)
    }
    /// An enum and its items.
    fn enum_rows(&self, name: &str) -> Option<Vec<String>> {
        let name = name.strip_prefix("Enum.").unwrap_or(name);
        let e = arr(&self.dump["Enums"])
            .iter()
            .find(|e| text(&e["Name"]) == name)?;
        let y = self.y("enums", name);
        let mut rows = vec![format!(
            "Enum.{name}|Enum|{}|{}",
            field(&joined(&e["Tags"])),
            field(&summary(&y))
        )];
        for item in arr(&e["Items"]) {
            let n = text(&item["Name"]);
            let entry = arr(&y["items"])
                .iter()
                .find(|v| text(&v["name"]) == n)
                .unwrap_or(&Value::Null);
            rows.push(format!(
                "Enum.{name}.{n}|{}|{}|{}",
                s(&item["Value"]),
                field(&joined(&item["Tags"])),
                field(&summary(entry))
            ));
        }
        Some(rows)
    }
    /// Classes, members, enums and enum items whose full name holds every word and whose own
    /// name holds one: exact names first, then prefixes.
    fn find(&self, words: &[String]) -> Vec<String> {
        let words: Vec<String> = words
            .iter()
            .flat_map(|w| w.split_whitespace())
            .map(str::to_lowercase)
            .collect();
        let mut hits: Vec<(u8, String)> = Vec::new();
        let mut add = |owner: &str, name: &str, kind: &str, tags: String| {
            let own = name.to_lowercase();
            let full = if owner.is_empty() {
                name.to_owned()
            } else {
                format!("{owner}.{name}")
            };
            let lower = full.to_lowercase();
            if words.iter().all(|w| lower.contains(w)) && words.iter().any(|w| own.contains(w)) {
                let rank = if words.contains(&own) {
                    0
                } else if words.iter().any(|w| own.starts_with(w.as_str())) {
                    1
                } else {
                    2
                };
                hits.push((rank, format!("{full}|{kind}|{}", field(&tags))));
            }
        };
        for c in self.classes() {
            let class = text(&c["Name"]);
            add("", class, "Class", joined(&c["Tags"]));
            for m in arr(&c["Members"]) {
                add(
                    class,
                    text(&m["Name"]),
                    text(&m["MemberType"]),
                    [joined(&m["Tags"]), restrictions(m)]
                        .into_iter()
                        .filter(|x| !x.is_empty())
                        .collect::<Vec<_>>()
                        .join(","),
                );
            }
        }
        for e in arr(&self.dump["Enums"]) {
            let owner = format!("Enum.{}", text(&e["Name"]));
            add("Enum", text(&e["Name"]), "Enum", joined(&e["Tags"]));
            for item in arr(&e["Items"]) {
                add(
                    &owner,
                    text(&item["Name"]),
                    "EnumItem",
                    joined(&item["Tags"]),
                );
            }
        }
        hits.sort_by_key(|(rank, _)| *rank);
        hits.into_iter().map(|(_, row)| row).collect()
    }
    fn ops(&self, name: &str) -> Vec<(String, String, String, String, String)> {
        let y = self.y("datatypes", name);
        let mut rows: Vec<_> = arr(&y["math_operations"])
            .iter()
            .map(|v| {
                (
                    text(&v["operation"]).to_owned(),
                    text(&v["type_a"]).to_owned(),
                    text(&v["type_b"]).to_owned(),
                    text(&v["return_type"]).to_owned(),
                    "doc".to_owned(),
                )
            })
            .collect();
        let syn: Vec<_> = rows
            .iter()
            .filter(|(o, a, b, _, _)| {
                ["*", "/", "//"].contains(&o.as_str()) && b == "number" && a != "number"
            })
            .map(|(o, a, _, r, _)| {
                (
                    o.clone(),
                    "number".into(),
                    a.clone(),
                    r.clone(),
                    "syn".into(),
                )
            })
            .collect();
        rows.extend(syn);
        rows
    }
    fn build_find(&self, stamp: bool) -> Value {
        let mut classes = serde_json::Map::new();
        for c in self.classes() {
            let name = text(&c["Name"]);
            let y = self.y("classes", name);
            let mut members = serde_json::Map::new();
            for (n, e) in Self::members(&y) {
                let sum = summary(&e);
                if !sum.is_empty() {
                    members.insert(n, json!(sum));
                }
            }
            classes.insert(
                name.into(),
                json!({"summary":line(&y["summary"]),"members":members}),
            );
        }
        let mut enums = serde_json::Map::new();
        for e in arr(&self.dump["Enums"]) {
            let n = text(&e["Name"]);
            let sum = line(&self.y("enums", n)["summary"]);
            if !sum.is_empty() {
                enums.insert(n.into(), json!(sum));
            }
        }
        let mut out = json!({"schema":1,"classes":classes,"enums":enums});
        if stamp {
            out["api_dump_sha256"] = json!(sha(&self.cache.join("API-Dump.json")));
            out["creator_docs_revision"] = json!(self.rev());
        }
        out
    }
}

fn front(path: &Path) -> (Value, String) {
    let t = fs::read_to_string(path).unwrap_or_default();
    if let Some(rest) = t.strip_prefix("---\n") {
        if let Some((fm, body)) = rest.split_once("\n---") {
            let body = body.strip_prefix('\n').unwrap_or(body);
            let mut map = serde_json::Map::new();
            for l in fm.lines() {
                if let Some((k, v)) = l.split_once(':') {
                    if k == "title" || k == "description" {
                        let x = v.trim();
                        let val = serde_yaml::from_str::<Value>(x).unwrap_or(json!(x));
                        map.insert(k.into(), val);
                    }
                }
            }
            return (json!(map), body.into());
        }
    }
    (Value::Null, t)
}
fn slug(s: &str) -> String {
    Regex::new("[^a-z0-9]+")
        .unwrap()
        .replace_all(&s.to_lowercase(), "-")
        .trim_matches('-')
        .to_owned()
}
impl Corpus {
    fn build_docs(&self) -> Value {
        let mut out = Vec::new();
        for e in walkdir::WalkDir::new(&self.content)
            .into_iter()
            .filter_map(|x| x.ok())
            .filter(|x| x.file_type().is_file())
        {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("md") {
                continue;
            }
            let rel = path
                .strip_prefix(&self.content)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if ["education/", "production/", "creator-programs/"]
                .iter()
                .any(|p| rel.starts_with(p))
                || (rel.starts_with("resources/")
                    && !["resources/modules/", "resources/feature-packages/"]
                        .iter()
                        .any(|p| rel.starts_with(p)))
            {
                continue;
            }
            let (fm, _) = front(path);
            if fm.get("title").is_some() {
                out.push(json!({"path":rel,"title":s(&fm["title"]),"description":if fm["description"].is_null(){String::new()}else{s(&fm["description"])}}));
            }
        }
        json!(out)
    }
    /// Docs pages with their titles: the guides in the docs index, then the engine reference.
    fn pages(&self) -> Vec<(String, String)> {
        let mut pages: Vec<(String, String)> = arr(&json_file(&self.cache.join("docs_index.json")))
            .iter()
            .map(|e| (text(&e["path"]).to_owned(), text(&e["title"]).to_owned()))
            .collect();
        for entry in walkdir::WalkDir::new(&self.engine)
            .sort_by_file_name()
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            if path.extension().and_then(|x| x.to_str()) == Some("yaml") {
                if let Ok(rel) = path.strip_prefix(&self.content) {
                    let title = path.file_stem().unwrap_or_default().to_string_lossy();
                    pages.push((rel.to_string_lossy().replace('\\', "/"), title.into_owned()));
                }
            }
        }
        pages
    }
    /// The docs passages that hold every word of a query, or else its rarest ones: best first,
    /// at most 3 a page. Words such as `how` do not count.
    fn search(&self, query: &str) -> Search {
        let mut words: Vec<String> = Vec::new();
        for word in query.split_whitespace().map(str::to_lowercase) {
            if !words.contains(&word) {
                words.push(word);
            }
        }
        if words.iter().any(|w| !COMMON_WORDS.contains(&w.as_str())) {
            words.retain(|w| !COMMON_WORDS.contains(&w.as_str()));
        }
        let phrase = words.join(" ");
        let pages: Vec<(String, String, String, String)> = self
            .pages()
            .into_iter()
            .map(|(path, title)| {
                let source = fs::read_to_string(self.content.join(&path)).unwrap_or_default();
                let lower = source.to_lowercase();
                (path, title, source, lower)
            })
            .collect();
        // A word on fewer pages weighs more, so a partial match keeps the telling words.
        let weights: Vec<(&str, usize)> = words
            .iter()
            .map(|w| {
                let on = pages.iter().filter(|page| page.3.contains(w)).count();
                let rarity = (pages.len().max(1) as f64 / on.max(1) as f64).ln();
                (w.as_str(), 1 + (rarity * 1000.0) as usize)
            })
            .collect();
        let held = |lower: &str| -> usize {
            let present = weights.iter().filter(|(w, _)| lower.contains(w));
            present.map(|(_, weight)| weight).sum()
        };
        let full = held(&phrase);
        let mut hits: Vec<Passage> = Vec::new();
        let mut total = 0;
        let mut best = 1;
        for (path, title, source, lower) in &pages {
            if held(lower) < best {
                continue;
            }
            let title_words = title.to_lowercase();
            let name = format!(
                "{title_words} {}",
                path.to_lowercase().replace(['-', '/'], " ")
            );
            let page_score =
                3 * usize::from(held(&name) == full) + usize::from(title_words == phrase);
            let mut found = Vec::new();
            for block in blocks(source, path.ends_with(".yaml"), title) {
                let joined = block.text();
                let lower = joined.to_lowercase();
                let weight = held(&lower);
                if weight < best {
                    continue;
                }
                if weight > best {
                    best = weight;
                    total = 0;
                    hits.clear();
                    found.clear();
                }
                total += 1;
                let line = block
                    .lines
                    .iter()
                    .max_by_key(|(at, l)| (held(&l.to_lowercase()), std::cmp::Reverse(*at)));
                found.push(Passage {
                    score: page_score
                        + 2 * usize::from(held(&block.section.to_lowercase()) == full)
                        + 2 * usize::from(lower.contains(&phrase))
                        + usize::from(!block.heading),
                    path: path.clone(),
                    line: line.map_or(1, |(at, _)| *at),
                    text: joined,
                    section: block.section,
                });
            }
            found.sort_by_key(|hit| std::cmp::Reverse(hit.score));
            found.truncate(3);
            hits.extend(found);
        }
        hits.sort_by_key(|hit| std::cmp::Reverse(hit.score));
        let first = hits
            .first()
            .map_or(String::new(), |hit| hit.text.to_lowercase());
        let missing = words
            .iter()
            .filter(|w| !first.contains(*w))
            .cloned()
            .collect();
        Search {
            hits,
            total,
            words,
            missing,
        }
    }
    /// Prints the best docs passages for a text, each with its page and line.
    fn docs(&self, query: &str) -> i32 {
        if !json_file(&self.cache.join("docs_index.json")).is_array() {
            println!("ENV|docs-index-absent-or-malformed|harness api --sync");
            return 3;
        }
        let found = self.search(query);
        let shown = found.records();
        if shown.is_empty() {
            println!("miss|{query}|no page holds these words");
        }
        for row in &shown {
            println!("{}", passage_row(row));
        }
        if !shown.is_empty() && !found.missing.is_empty() {
            println!(
                "note|no passage holds every word; the first lacks {}",
                found.missing.join(", ")
            );
        }
        if found.total > shown.len() {
            println!(
                "note|{} of {} passages, at most 3 a page; add a word to narrow",
                shown.len(),
                found.total
            );
        }
        if !self.held_records(query).is_empty() {
            println!("note|the harness holds entries on these words: harness api behavior {query}");
        }
        println!("{}", self.source_row(&self.provenance()));
        if shown.is_empty() {
            2
        } else {
            0
        }
    }
    /// Prints the text of each named entry or page; false when one is missing.
    fn docs_text(&self, specs: &[String]) -> bool {
        let mut complete = true;
        for (i, spec) in specs.iter().enumerate() {
            if i > 0 {
                println!();
            }
            let page = spec.split('#').next().unwrap_or("");
            let found = if page.contains('/') || page.ends_with(".md") || page.ends_with(".yaml") {
                self.page_text(spec)
            } else {
                self.entry_docs(spec)
            };
            match found {
                Some(found) => println!("{}", found.trim()),
                None => {
                    println!("miss|{spec}|no such member or page; harness api docs <text> searches the pages");
                    complete = false;
                }
            }
        }
        complete
    }
    /// The docs of `Class.Member`, inherited ones included, or of a whole class, datatype,
    /// library, enum or globals page without its members.
    fn entry_docs(&self, spec: &str) -> Option<String> {
        let spec = ["Class.", "Datatype.", "Library.", "Enum.", "Global."]
            .iter()
            .find_map(|prefix| spec.strip_prefix(prefix))
            .unwrap_or(spec);
        let (name, member) = target(spec.trim_end_matches("()"))?;
        for kind in ["classes", "datatypes", "libraries", "enums", "globals"] {
            let pages = if kind == "classes" {
                self.chain(&name)
            } else {
                vec![name.clone()]
            };
            for page in pages {
                let path = format!("reference/engine/{kind}/{page}.yaml");
                let Ok(source) = fs::read_to_string(self.content.join(&path)) else {
                    continue;
                };
                let y: Value = serde_yaml::from_str(&source).unwrap_or(Value::Null);
                // What the harness holds comes before the docs text: a measured note overrides it.
                let place = |at: usize| {
                    let mut out = vec![format!("{path}:{at}")];
                    if kind == "classes" {
                        out.extend(self.held_rows(&page, member.as_deref()));
                    }
                    out.join("\n")
                };
                let Some(member) = &member else {
                    return Some(entry_text(&y, &place(page_line(&source))));
                };
                let entries: Vec<String> = ENTRY_GROUPS
                    .iter()
                    .flat_map(|group| arr(&y[*group]))
                    .filter(|e| short_name(text(&e["name"])) == member)
                    .zip(
                        entry_lines(&source)
                            .into_iter()
                            .filter(|(_, n)| short_name(n) == member),
                    )
                    .map(|(e, (at, _))| entry_text(e, &place(at)))
                    .collect();
                if !entries.is_empty() {
                    return Some(entries.join("\n"));
                }
            }
        }
        None
    }
    /// A docs page or one `#heading` of it. A page over 20 KB gives its members or headings.
    fn page_text(&self, spec: &str) -> Option<String> {
        let (rel, anchor) = spec
            .split_once('#')
            .map_or((spec, None), |(page, anchor)| (page, Some(slug(anchor))));
        let path = self.content.join(rel);
        let source = fs::read_to_string(&path).ok()?;
        let (_, body) = front(&path);
        let Some(anchor) = anchor.filter(|a| !a.is_empty()) else {
            if body.len() < 20 * 1024 {
                return Some(body);
            }
            let (how, parts) = if rel.ends_with(".yaml") {
                ("name one: harness api doc <member>", entry_lines(&source))
            } else {
                (
                    "name one: harness api doc <page>#<heading>",
                    headings(&source),
                )
            };
            let rows: Vec<String> = parts
                .into_iter()
                .map(|(at, name)| format!("{rel}:{at}|{name}"))
                .collect();
            return Some(format!(
                "{rel}|{} KB|{how}\n{}",
                body.len() / 1024,
                rows.join("\n")
            ));
        };
        let re = Regex::new(HEADING).unwrap();
        let mut out = Vec::new();
        let mut level = 0;
        for l in body.split('\n') {
            if let Some(c) = re.captures(l) {
                if level > 0 && c[1].len() <= level {
                    break;
                }
                if level == 0 && slug(&c[2]) == anchor {
                    level = c[1].len();
                }
            }
            if level > 0 {
                out.push(l);
            }
        }
        (!out.is_empty()).then(|| out.join("\n"))
    }
}

/// A Markdown heading: its marks, then its text.
const HEADING: &str = r"^(#{1,6})\s+(.+)$";
/// The lists that hold a reference page's entries.
const ENTRY_GROUPS: [&str; 8] = [
    "constructors",
    "constants",
    "properties",
    "methods",
    "functions",
    "events",
    "callbacks",
    "items",
];

/// Words a docs search ignores when the query holds others.
const COMMON_WORDS: [&str; 24] = [
    "a", "an", "and", "are", "can", "do", "does", "for", "how", "i", "in", "is", "it", "of", "on",
    "or", "the", "to", "what", "when", "where", "which", "why", "with",
];

/// What a docs search found: the best passages, how many match as well, the words searched and
/// the ones the first passage lacks.
struct Search {
    hits: Vec<Passage>,
    total: usize,
    words: Vec<String>,
    missing: Vec<String>,
}

impl Search {
    /// The best 20 passages as records.
    fn records(&self) -> Vec<Value> {
        self.hits
            .iter()
            .take(20)
            .map(|p| json!({"path":p.path,"line":p.line,"section":p.section,"text":excerpt(&p.text, &self.words)}))
            .collect()
    }
}

struct Passage {
    score: usize,
    path: String,
    line: usize,
    section: String,
    text: String,
}

fn passage_row(p: &Value) -> String {
    format!(
        "{}:{}|{}|{}",
        text(&p["path"]),
        p["line"],
        field(text(&p["section"])),
        text(&p["text"])
    )
}

/// Consecutive lines of a docs page under one heading or member.
struct Block<'a> {
    section: String,
    heading: bool,
    lines: Vec<(usize, &'a str)>,
}

impl Block<'_> {
    fn text(&self) -> String {
        let lines: Vec<&str> = self.lines.iter().map(|(_, l)| *l).collect();
        lines.join(" ")
    }
}

/// A docs page cut at headings, blank lines, list items, table rows and YAML keys.
fn blocks<'a>(source: &'a str, yaml: bool, title: &str) -> Vec<Block<'a>> {
    let heading = Regex::new(HEADING).unwrap();
    let key = Regex::new(r"^(?:- )?([a-z][A-Za-z_]*):(?:\s+(.*))?$").unwrap();
    let mut out: Vec<Block> = Vec::new();
    let mut section = title.to_owned();
    let mut open = false;
    for (i, raw) in source.lines().enumerate() {
        let mut content = raw.trim();
        let mut stays_open = true;
        if content.is_empty()
            || content == "---"
            || content.starts_with("```")
            || (yaml && raw.starts_with('#'))
        {
            open = false;
            continue;
        }
        if let Some(name) = raw.strip_prefix("  - name: ").filter(|_| yaml) {
            section = if name.contains(['.', ':']) {
                name.to_owned()
            } else {
                format!("{title}.{name}")
            };
            content = name;
            (open, stays_open) = (false, false);
        } else if let Some(c) = key.captures(content).filter(|_| yaml) {
            open = false;
            let value = c.get(2).map_or("", |v| v.as_str());
            if value.len() < 3
                || !["summary", "description", "deprecation_message"].contains(&&c[1])
            {
                continue;
            }
            content = value;
        } else if let Some(c) = heading.captures(raw).filter(|_| !yaml) {
            section = c[2].trim().to_owned();
            content = raw.trim_start_matches('#').trim();
            (open, stays_open) = (false, false);
        } else if content.starts_with(['|', '*']) || content.starts_with("- ") {
            open = false;
        }
        if !open {
            out.push(Block {
                section: section.clone(),
                heading: !stays_open,
                lines: Vec::new(),
            });
        }
        if let Some(block) = out.last_mut() {
            block.lines.push((i + 1, content));
        }
        open = stays_open;
    }
    out
}

/// About 200 characters of a passage around the first query word it holds.
fn excerpt(passage: &str, words: &[String]) -> String {
    let clean = line(&json!(passage));
    if clean.chars().count() <= 220 {
        return clean;
    }
    let lower = clean.to_lowercase();
    let at = words
        .iter()
        .filter_map(|w| lower.find(w.as_str()))
        .min()
        .map_or(0, |at| lower[..at].chars().count());
    let from = at.saturating_sub(60);
    let cut: String = clean.chars().skip(from).take(200).collect();
    let more = from + 200 < clean.chars().count();
    format!(
        "{}{cut}{}",
        if from > 0 { "…" } else { "" },
        if more { "…" } else { "" }
    )
}

/// The headings of a docs page with their lines.
fn headings(source: &str) -> Vec<(usize, String)> {
    let re = Regex::new(HEADING).unwrap();
    source
        .lines()
        .enumerate()
        .filter_map(|(i, l)| re.captures(l).map(|c| (i + 1, c[2].trim().to_owned())))
        .collect()
}
/// The entries of a reference page with their lines, in page order.
fn entry_lines(source: &str) -> Vec<(usize, String)> {
    source
        .lines()
        .enumerate()
        .filter_map(|(i, l)| {
            let name = l.strip_prefix("  - name: ")?;
            Some((i + 1, name.trim().trim_matches(['\'', '"']).to_owned()))
        })
        .collect()
}
/// The line of a reference page's own name.
fn page_line(source: &str) -> usize {
    source
        .lines()
        .position(|l| l.starts_with("name: "))
        .map_or(1, |i| i + 1)
}
/// The member part of a docs name such as `CFrame:Lerp`.
fn short_name(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

/// A reference entry as text: signature, page and line, summary, description, parameters,
/// returns, tags and deprecation.
fn entry_text(entry: &Value, place: &str) -> String {
    let name = text(&entry["name"]);
    let types =
        |key: &str| -> Vec<&str> { arr(&entry[key]).iter().map(|v| text(&v["type"])).collect() };
    let mut out = if entry["parameters"].is_array() || entry["returns"].is_array() {
        let parameters: Vec<String> = arr(&entry["parameters"])
            .iter()
            .map(|p| {
                let default = Some(s(&p["default"])).filter(|_| !p["default"].is_null());
                format!(
                    "{}: {}{}",
                    text(&p["name"]),
                    text(&p["type"]),
                    default.map_or(String::new(), |d| format!(" = {d}"))
                )
            })
            .collect();
        let returns = types("returns").join(", ");
        let returns = if returns.is_empty() {
            String::new()
        } else {
            format!(" -> {returns}")
        };
        format!("{name}({}){returns}", parameters.join(", "))
    } else if entry["type"].is_string() {
        format!("{name}: {}", text(&entry["type"]))
    } else if !entry["value"].is_null() {
        format!("{name} = {}", s(&entry["value"]))
    } else {
        name.to_owned()
    };
    out.push_str(&format!("\n{place}\n"));
    let deprecation = text(&entry["deprecation_message"]).trim();
    if !deprecation.is_empty() {
        out.push_str(&format!("Deprecated: {deprecation}\n"));
    }
    let tags = joined(&entry["tags"]);
    if !tags.is_empty() {
        out.push_str(&format!("Tags: {tags}\n"));
    }
    let summary = text(&entry["summary"]).trim();
    let description = text(&entry["description"]).trim();
    if !summary.is_empty() {
        out.push_str(&format!("\n{summary}\n"));
    }
    if !description.is_empty() && description != summary {
        out.push_str(&format!("\n{description}\n"));
    }
    for (title, key) in [("Parameters", "parameters"), ("Returns", "returns")] {
        let rows: Vec<String> = arr(&entry[key])
            .iter()
            .filter(|v| !text(&v["summary"]).trim().is_empty())
            .map(|v| {
                let label = Some(text(&v["name"]))
                    .filter(|n| !n.is_empty())
                    .unwrap_or(text(&v["type"]));
                format!("- {label}: {}", line(&v["summary"]))
            })
            .collect();
        if !rows.is_empty() {
            out.push_str(&format!("\n{title}:\n{}\n", rows.join("\n")));
        }
    }
    out
}

fn throws(prose: &str) -> bool {
    let re = Regex::new(r"(?i)\bthrows?\b|\bwill throw\b|\bthrowing\b|\berror will be (?:generated|raised|thrown)\b|\ban error is (?:generated|raised|thrown)\b|\braises? an error\b|\bwill (?:error|raise)\b|\berrors? (?:if|when|upon|on)\b|\bresults? in an error\b").unwrap();
    let neg = Regex::new(r"(?i)\b(?:not|never|no|without|rather than)\s+(?:\w+\s+){0,2}$").unwrap();
    let result = re.find_iter(prose).any(|m| {
        let mut start = m.start().saturating_sub(24);
        while !prose.is_char_boundary(start) {
            start += 1;
        }
        !neg.is_match(&prose[start..m.start()])
    });
    result
}
impl Corpus {
    fn thrown(&self, kind: &str) -> HashSet<String> {
        let mut out = HashSet::new();
        let dir = self.engine.join(kind);
        let Ok(entries) = fs::read_dir(dir) else {
            return out;
        };
        for ent in entries.flatten() {
            let path = ent.path();
            if path.extension().and_then(|x| x.to_str()) != Some("yaml") {
                continue;
            }
            let y = yaml(&path);
            let cls = text(&y["name"]);
            let groups: &[&str] = if kind == "classes" {
                &["properties", "methods", "events", "callbacks"]
            } else {
                &["properties", "functions"]
            };
            for group in groups {
                for e in arr(&y[*group]) {
                    let prose = format!("{} {}", text(&e["summary"]), text(&e["description"]))
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if throws(&prose) {
                        let name = text(&e["name"]);
                        out.insert(if kind == "classes" {
                            format!(
                                "{}:{}",
                                if cls.is_empty() {
                                    path.file_stem().and_then(|x| x.to_str()).unwrap_or("")
                                } else {
                                    cls
                                },
                                name.rsplit(['.', ':']).next().unwrap_or("")
                            )
                        } else {
                            name.into()
                        });
                    }
                }
            }
        }
        out
    }
    fn globals(&self, updates: Option<&str>) -> Result<()> {
        let mut services = Vec::new();
        let mut nc = Vec::new();
        let mut constraints = Vec::new();
        let mut bodies = Vec::new();
        let mut yields = Vec::new();
        let mut canyield = Vec::new();
        let mut safe = Vec::new();
        let mut streaming = Vec::new();
        for c in self.classes() {
            let name = text(&c["Name"]);
            if contains(&c["Tags"], "Service") {
                services.push(name.to_owned());
            }
            if contains(&c["Tags"], "NotCreatable") {
                nc.push(name.to_owned());
            }
            let chain = self.chain(name);
            if chain.iter().any(|s| s == "Constraint") {
                constraints.push(name.to_owned());
            }
            if chain.iter().any(|s| s == "BodyMover") {
                bodies.push(name.to_owned());
            }
            for m in arr(&c["Members"]) {
                let key = format!("{name}:{}", text(&m["Name"]));
                if contains(&m["Tags"], "Yields") {
                    yields.push(key.clone());
                }
                if contains(&m["Tags"], "CanYield") {
                    canyield.push(key.clone());
                }
                let ts = text(&m["ThreadSafety"]);
                if ts == "Safe" || ts == "ReadSafe" {
                    safe.push((key, ts.to_owned()));
                }
                if (name == "Workspace" || name == "Model")
                    && m["MemberType"] == "Property"
                    && text(&m["Name"]).contains("Stream")
                {
                    let sec = &m["Security"];
                    let write = if sec.is_object() {
                        text(&sec["Write"])
                    } else {
                        text(sec)
                    };
                    let mut tags = arr(&m["Tags"])
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect::<Vec<_>>();
                    if !write.is_empty() && write != "None" {
                        tags.push(write.into());
                    }
                    streaming.push((text(&m["Name"]).to_owned(), name.to_owned(), tags.join(",")));
                }
            }
        }
        services.sort();
        nc.sort();
        constraints.sort();
        bodies.sort();
        yields.sort();
        canyield.sort();
        safe.sort();
        streaming.sort();
        let mut thrown = self.thrown("classes");
        thrown.extend(self.thrown("libraries"));
        let mut thrown: Vec<_> = thrown.into_iter().collect();
        thrown.sort();
        let mut ops = Vec::new();
        for dt in [
            "Vector2",
            "Vector3",
            "Vector2int16",
            "Vector3int16",
            "CFrame",
            "UDim",
            "UDim2",
        ] {
            ops.extend(self.ops(dt));
        }
        let docops = ops.iter().filter(|x| x.4 == "doc").count();
        let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
        let mut lines = vec![
            "-- generated by api_dump --emit-globals; refresh explicitly after an API dump update"
                .to_owned(),
            "return {".into(),
            format!(
                "\tservices = {{ {} }},",
                services
                    .iter()
                    .map(|s| quote(s))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ];
        for (key, values) in [
            ("notcreatable", &nc),
            ("constraints", &constraints),
            ("bodymovers", &bodies),
            ("yields", &yields),
            ("canyield", &canyield),
            ("throws", &thrown),
        ] {
            lines.push(format!("\t{key} = {{"));
            for v in values {
                lines.push(format!("\t\t[{}] = true,", quote(v)));
            }
            lines.push("\t},".into());
        }
        lines.push("\tthreadsafe = {".into());
        for (k, v) in safe {
            lines.push(format!("\t\t[{}] = {},", quote(&k), quote(&v)));
        }
        lines.push("\t},".into());
        lines.push("\tstreaming = {".into());
        for (n, c, t) in streaming {
            lines.push(format!(
                "\t\t[{}] = {{ class = {}, tags = {} }},",
                quote(&n),
                quote(&c),
                quote(&t)
            ));
        }
        lines.push("\t},".into());
        lines.push("\tops = {".into());
        for (o, a, b, r, src) in ops {
            lines.push(format!(
                "\t\t{{ op = {}, a = {}, b = {}, ret = {}, src = {} }},",
                quote(&o),
                quote(&a),
                quote(&b),
                quote(&r),
                quote(&src)
            ));
        }
        lines.push("\t},".into());
        lines.push("\tupdates = {".into());
        let mut versions = Vec::new();
        if let Some(dir) = updates {
            if let Ok(entries) = fs::read_dir(dir) {
                let re = Regex::new("ReleaseDate\\s*=\\s*\"([^\"]+)\"").unwrap();
                for e in entries.flatten() {
                    let path = e.path();
                    if !["lua", "luau"]
                        .contains(&path.extension().and_then(|x| x.to_str()).unwrap_or(""))
                        || ["init.lua", "init.luau"]
                            .contains(&path.file_name().and_then(|x| x.to_str()).unwrap_or(""))
                    {
                        continue;
                    }
                    if let Ok(t) = fs::read_to_string(&path) {
                        if let Some(m) = re.captures(&t) {
                            versions.push((
                                path.file_stem().unwrap().to_string_lossy().to_string(),
                                m[1].to_owned(),
                            ));
                        }
                    }
                }
            }
        }
        versions.sort();
        for (k, v) in versions {
            lines.push(format!("\t\t[{}] = {},", quote(&k), quote(&v)));
        }
        lines.push("\t},".into());
        lines.push("}".into());
        fs::create_dir_all(&self.cache)?;
        let path = self.cache.join("api_globals.luau");
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, format!("{}\n", lines.join("\n")))?;
        fs::rename(tmp, &path)?;
        println!(
            "{}|{}c|{}s|{}ops|{}throws",
            path.display(),
            self.classes().len(),
            services.len(),
            docops,
            thrown.len()
        );
        Ok(())
    }
    fn sync(&mut self) -> Result<i32> {
        let docs = self.cache.join("creator-docs");
        let index_path = self.cache.join("docs_index.json");
        let manifest_path = self.cache.join("corpus-refresh.json");
        let manifest = json_file(&manifest_path);
        let assets = if !self.cache.join("API-Dump.json").is_file() {
            Some("API-Dump.json is missing")
        } else if !docs.join(".git").is_dir() {
            Some("Creator Docs .git is missing")
        } else if !self.engine.is_dir() {
            Some("Creator Docs engine corpus is missing")
        } else if !index_path.is_file() {
            Some("docs_index.json is missing")
        } else if !self.dump["Classes"].is_array() || !self.dump["Enums"].is_array() {
            Some("API-Dump.json has an invalid schema")
        } else if !json_file(&index_path).is_array() {
            Some("docs_index.json has an invalid schema")
        } else if !walkdir::WalkDir::new(&self.engine)
            .into_iter()
            .filter_map(|e| e.ok())
            .any(|e| {
                ["yaml", "yml"]
                    .contains(&e.path().extension().and_then(|x| x.to_str()).unwrap_or(""))
            })
        {
            Some("Creator Docs engine corpus has no YAML records")
        } else {
            None
        };
        let age = manifest["refreshed_at"].as_f64().map(|t| now() - t);
        let malformed = assets.is_some_and(|e| !e.contains("missing"))
            || (assets.is_none()
                && manifest_path.exists()
                && (age.is_none() || age.is_some_and(|a| a < -300.0)));
        if assets.is_none() && age.is_some_and(|a| (-300.0..86400.0).contains(&a)) {
            println!("sync|fresh|no network or Creator Docs Git writes");
            let idx = json_file(&self.cache.join("find_index.json"));
            if idx["schema"] != 1
                || !idx["classes"].is_object()
                || !idx["enums"].is_object()
                || ["api_dump_sha256", "creator_docs_revision"]
                    .iter()
                    .any(|k| text(&manifest[*k]).is_empty() || manifest[*k] != idx[*k])
            {
                atomic_json(&self.cache.join("find_index.json"), &self.build_find(true))?;
                println!("find-index|rebuilt|local corpus");
            }
            return Ok(0);
        }
        if malformed {
            println!(
                "sync|repairing-malformed|{}",
                assets.unwrap_or(if age.is_none() {
                    "successful-refresh timestamp is malformed"
                } else {
                    "successful-refresh timestamp is in the future"
                })
            );
        }
        let find = self.cache.join("find_index.json");
        let _ = fs::remove_file(&find);
        println!("find-index|deleted|{}", find.display());
        fs::create_dir_all(&self.cache)?;
        let download = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .user_agent("harness/api_dump")
            .build()?
            .get(DUMP_URL)
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.bytes());
        let data = match download {
            Ok(v) => v,
            Err(e) => {
                println!("ENV|api-dump-sync-failed|check network/cache permission, then retry harness api --sync: {}",e.to_string().chars().take(120).collect::<String>());
                return Ok(3);
            }
        };
        let dump: Value = serde_json::from_slice(&data).unwrap_or(Value::Null);
        if !dump["Classes"].is_array() || !dump["Enums"].is_array() {
            println!("ENV|api-dump-malformed|retry harness api --sync after the upstream response is valid");
            return Ok(3);
        }
        let target = self.cache.join("API-Dump.json");
        let tmp = target.with_extension(format!("{}.tmp", std::process::id()));
        if let Err(e) = fs::write(&tmp, &data).and_then(|_| fs::rename(&tmp, &target)) {
            let _ = fs::remove_file(&tmp);
            println!("ENV|api-dump-sync-failed|check network/cache permission, then retry harness api --sync: {}",e.to_string().chars().take(120).collect::<String>());
            return Ok(3);
        }
        self.dump = dump;
        println!("dump|synced|{} bytes", data.len());
        let git = |args: &[&std::ffi::OsStr]| {
            Command::new("git")
                .env("GIT_LFS_SKIP_SMUDGE", "1")
                .env("GIT_OPTIONAL_LOCKS", "0")
                .args(args)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        if !docs.join(".git").is_dir() {
            let clone = self
                .cache
                .join(format!("creator-docs.sync-{}", std::process::id()));
            let _ = fs::remove_dir_all(&clone);
            if !git(&[
                "clone".as_ref(),
                "--depth".as_ref(),
                "1".as_ref(),
                "https://github.com/Roblox/creator-docs".as_ref(),
                clone.as_os_str(),
            ]) {
                let _ = fs::remove_dir_all(clone);
                println!("ENV|creator-docs-sync-failed|check network/cache permission, then retry harness api --sync");
                return Ok(3);
            }
            let quarantine = if docs.exists() {
                let q = self
                    .cache
                    .join(format!("creator-docs.malformed-{}", now() as u64));
                if let Err(e) = fs::rename(&docs, &q) {
                    let _ = fs::remove_dir_all(&clone);
                    println!(
                        "ENV|creator-docs-sync-failed|could not quarantine malformed cache: {}",
                        e.to_string().chars().take(120).collect::<String>()
                    );
                    return Ok(3);
                }
                Some(q)
            } else {
                None
            };
            if let Err(e) = fs::rename(&clone, &docs) {
                if let Some(q) = quarantine {
                    let _ = fs::rename(q, &docs);
                }
                let _ = fs::remove_dir_all(clone);
                println!(
                    "ENV|creator-docs-sync-failed|could not install repaired cache: {}",
                    e.to_string().chars().take(120).collect::<String>()
                );
                return Ok(3);
            }
            println!("docs|cloned|{}", docs.display());
        } else {
            if malformed
                && !git(&[
                    "-C".as_ref(),
                    docs.as_os_str(),
                    "restore".as_ref(),
                    "--source=HEAD".as_ref(),
                    "--worktree".as_ref(),
                    "--".as_ref(),
                    ".".as_ref(),
                ])
            {
                println!(
                    "ENV|creator-docs-sync-failed|could not restore malformed generated docs cache"
                );
                return Ok(3);
            }
            if !git(&[
                "-C".as_ref(),
                docs.as_os_str(),
                "pull".as_ref(),
                "--ff-only".as_ref(),
                "--deepen".as_ref(),
                "50".as_ref(),
            ]) {
                println!("ENV|creator-docs-sync-failed|check network/cache permission, then retry harness api --sync");
                return Ok(3);
            }
            println!("docs|synced|{}", docs.display());
        }
        let index = self.build_docs();
        atomic_json(&index_path, &index)?;
        println!("index|rebuilt|{} files", arr(&index).len());
        if !self.engine.is_dir()
            || !walkdir::WalkDir::new(&self.engine)
                .into_iter()
                .filter_map(|e| e.ok())
                .any(|e| {
                    ["yaml", "yml"]
                        .contains(&e.path().extension().and_then(|x| x.to_str()).unwrap_or(""))
                })
        {
            println!("ENV|corpus-malformed|Creator Docs engine corpus has no YAML records");
            return Ok(3);
        }
        let idx = self.build_find(true);
        atomic_json(&find, &idx)?;
        println!(
            "find-index|rebuilt|{} classes, {} enums",
            idx["classes"].as_object().map_or(0, |o| o.len()),
            idx["enums"].as_object().map_or(0, |o| o.len())
        );
        atomic_json(
            &manifest_path,
            &json!({"refreshed_at":now(),"api_dump_sha256":sha(&self.cache.join("API-Dump.json")),"creator_docs_revision":self.rev()}),
        )?;
        println!("refresh|successful|{}", now() as u64);
        Ok(0)
    }
}

/// Runs one `harness api` verb and returns its exit code.
pub fn run(args: &[OsString]) -> Result<i32> {
    let mut args: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let is_help = |a: &String| a == "--help" || a == "-h";
    if args.is_empty() || is_help(&args[0]) {
        print!("{}", crate::family_help("api").unwrap_or_default());
        return Ok(0);
    }
    let verb = args.remove(0);
    let Some(help) = verb_help(&verb) else {
        println!("miss|{verb}|unknown verb; run harness api --help");
        return Ok(2);
    };
    if args.iter().any(is_help) {
        print!("{help}");
        return Ok(0);
    }
    let mut take = |flag: &str| {
        let before = args.len();
        args.retain(|a| a != flag);
        args.len() < before
    };
    let json =
        ["access", "inventory", "behavior", "batch"].contains(&verb.as_str()) && take("--json");
    let all = verb == "class" && take("--all");
    let names = args.join(" ");
    if !verb.starts_with("--")
        && (names.trim().is_empty() || args.iter().any(|a| a.starts_with("--")))
        || ["class", "enum"].contains(&verb.as_str()) && args.len() != 1
    {
        print!("{help}");
        return Ok(2);
    }
    let mut c = Corpus::new();
    if ["access", "inventory", "behavior", "batch"].contains(&verb.as_str()) {
        let queries = if verb == "batch" {
            batch_lookups(&args)
        } else {
            Some(vec![(verb.clone(), names.trim().to_owned())])
        };
        let Some(queries) = queries else {
            print!("{help}");
            return Ok(2);
        };
        let mut lookups = Vec::new();
        for (verb, query) in &queries {
            match c.lookups(verb, query) {
                Ok(found) => lookups.extend(found),
                Err(forms) => {
                    let miss = json!({"record":"miss","query":query,"next":forms});
                    if json {
                        println!("{}", evidence_record(miss));
                    } else {
                        println!("{}", miss_row(&miss));
                    }
                    return Ok(2);
                }
            }
        }
        if !c.need_dump() {
            return Ok(3);
        }
        return Ok(match (json, verb.as_str()) {
            (false, _) => print_lookups(&c, &lookups),
            (true, "batch") => print_batch_json(&c, &lookups),
            (true, _) => lookups.iter().map(|l| print_json(&c, l)).max().unwrap_or(0),
        });
    }
    if ["class", "enum", "find", "--check-overlay", "--emit-globals"].contains(&verb.as_str())
        && !c.need_dump()
        || ["docs", "doc", "--emit-globals"].contains(&verb.as_str()) && !c.need_docs()
    {
        return Ok(3);
    }
    match verb.as_str() {
        "--sync" => return c.sync(),
        "docs" => return Ok(c.docs(&names)),
        "doc" => {
            let complete = c.docs_text(&args);
            println!("\n{}", c.source_row(&c.provenance()));
            return Ok(if complete { 0 } else { 2 });
        }
        "class" | "enum" | "find" => {
            let p = c.provenance();
            let rows = match verb.as_str() {
                "class" => c.class_rows(&names, all, &p),
                "enum" => c.enum_rows(&names),
                _ => Some(c.find(&args)).filter(|rows| !rows.is_empty()),
            };
            let Some(mut rows) = rows else {
                println!(
                    "miss|{names}|no such name; harness api find <word> searches classes, members and enums"
                );
                return Ok(2);
            };
            let total = rows.len();
            if verb == "find" {
                rows.truncate(200);
            }
            print_rows(&rows);
            if rows.len() < total {
                println!("note|200 of {total} names; add a word to narrow");
            }
            println!("{}", c.source_row(&p));
        }
        "--emit-globals" => {
            let updates = args
                .iter()
                .position(|x| x == "--updates")
                .and_then(|i| args.get(i + 1))
                .map(String::as_str);
            c.globals(updates)?;
        }
        "--check-overlay" => {
            let re = Regex::new(r"^([A-Za-z0-9_]+)(?:[.:]([A-Za-z0-9_]+))?$").unwrap();
            let mut dead = false;
            for key in c.overlay.keys() {
                let valid = re.captures(key).is_some_and(|cap| {
                    c.class(&cap[1]).is_some_and(|cls| {
                        cap.get(2).is_none_or(|member| {
                            arr(&cls["Members"])
                                .iter()
                                .any(|m| text(&m["Name"]) == member.as_str())
                        })
                    })
                });
                if !valid {
                    println!("overlay|{key}|dead");
                    dead = true;
                }
            }
            return Ok(if dead { 2 } else { 0 });
        }
        _ => unreachable!("every verb in USAGE is handled"),
    }
    Ok(0)
}
