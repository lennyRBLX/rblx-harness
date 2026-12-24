//! Window tags: the broker's table of living Studio windows. A tag names one process by pid and
//! start time, with its role, place and connector `studio_id`, until that process ends. The
//! table lives in memory only.
use crate::studio_link::{is_transport_error, StudioRpc};
use crate::studio_session::{ProcessControl, StudioProcess};
use anyhow::{bail, ensure, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    process::Command,
    time::{Duration, Instant},
};

const ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Time one connector call may take while windows are listed. A connector that finds no Studio
/// says so after 5 s.
pub(super) const CALL: Duration = Duration::from_secs(8);
/// How long an empty connector list is asked again; a new connector process starts empty.
const SETTLE: Duration = Duration::from_secs(2);
/// A one-time reply holds a random `FLOOR` to `FLOOR + SPAN` bytes.
const FLOOR: u64 = 20_000;
const SPAN: u64 = 40_000;
/// Most bytes the connector adds around a reply; Studio 0.751 adds 152.
const WRAP: u64 = 1024;
/// One-time replies sent to a `studio_id` before its match counts as unsure.
const ROUNDS: usize = 6;

struct Window {
    tag: String,
    process: StudioProcess,
    /// The connector's list entry of the Studio this process is.
    studio: Option<Value>,
}

impl Window {
    fn studio_id(&self) -> Option<&str> {
        self.studio.as_ref()?["id"].as_str()
    }

    /// A Studio opened by hand names no role in its command line, but only Edit Studios and
    /// test processes have a connector entry.
    fn role(&self) -> &str {
        if self.process.role == "other" && self.studio.is_some() {
            "edit"
        } else {
            &self.process.role
        }
    }
}

pub(super) struct Windows {
    processes: ProcessControl,
    net_cmd: Option<Vec<String>>,
    places: BTreeMap<u64, String>,
    living: Vec<Window>,
    /// Every tag given out, so none is given twice.
    issued: BTreeSet<String>,
    /// Connector entries no process is tied to, with the reason.
    untied: Vec<(Value, String)>,
    /// Why the last listing could not ask the connector.
    unreachable: Option<String>,
}

fn random() -> [u8; 4] {
    let bytes = uuid::Uuid::new_v4().into_bytes();
    [bytes[0], bytes[1], bytes[2], bytes[3]]
}

/// Bytes sent so far on each loopback connection in `nettop -L 1 -x -J bytes_out` output, by
/// owning pid and connection. Each process line is followed by its connections.
fn sent_bytes(text: &str) -> Result<BTreeMap<(u32, String), u64>> {
    let mut lines = text.lines();
    ensure!(
        lines.next().is_some_and(|head| head.trim_matches(',') == "bytes_out"),
        "the system's connection list has no byte counts"
    );
    let mut out = BTreeMap::new();
    let mut owner = None;
    for line in lines {
        let (name, sent) = line.trim_end_matches(',').rsplit_once(',').unwrap_or((line, ""));
        if !name.contains("<->") {
            owner = name.rsplit_once('.').and_then(|(_, pid)| pid.parse::<u32>().ok());
        } else if let (Some(pid), Ok(sent)) = (owner, sent.parse::<u64>()) {
            out.insert((pid, name.to_string()), sent);
        }
    }
    Ok(out)
}

/// Processes with a connection that sent `size` bytes and at most `WRAP` more in between.
fn senders(
    before: &BTreeMap<(u32, String), u64>,
    after: &BTreeMap<(u32, String), u64>,
    size: u64,
) -> BTreeSet<u32> {
    after
        .iter()
        .filter(|(key, now)| {
            before
                .get(*key)
                .and_then(|then| now.checked_sub(*then))
                .is_some_and(|sent| (size..=size + WRAP).contains(&sent))
        })
        .map(|((pid, _), _)| *pid)
        .collect()
}

/// The datamodels to ask, best first, and the test side shown, from `get_studio_state`.
fn sides(state: &str) -> (Vec<String>, Option<String>) {
    let line = |name: &str| {
        state
            .lines()
            .find_map(|l| Some(l.split_once(name)?.1.split_once(':')?.1.trim().to_string()))
            .unwrap_or_default()
    };
    let available = line("Available DataModels");
    let focused = line("Focused DataModel");
    let test = ["Server", "Client"].iter().find(|s| focused == **s).map(|s| s.to_string());
    let mut order: Vec<String> = Vec::new();
    if available.split(',').any(|s| s.trim() == "Edit") || test.is_none() {
        order.push("Edit".into());
    }
    order.extend(test.clone());
    (order, test)
}

impl Windows {
    pub fn new(
        ps_cmd: Option<&str>,
        net_cmd: Option<&str>,
        places: BTreeMap<u64, String>,
    ) -> Result<Self> {
        Ok(Self {
            processes: ProcessControl::new(ps_cmd, None)?,
            net_cmd: net_cmd.map(shell_words::split).transpose()?,
            places,
            living: Vec::new(),
            issued: BTreeSet::new(),
            untied: Vec::new(),
            unreachable: None,
        })
    }

    fn sent(&self) -> Result<BTreeMap<(u32, String), u64>> {
        let output = match &self.net_cmd {
            Some(argv) => Command::new(&argv[0]).args(&argv[1..]).output()?,
            None => {
                ensure!(cfg!(target_os = "macos"), "matching a studio_id needs macOS");
                // `netstat` prints nothing for a process the harness starts.
                Command::new("/usr/bin/nettop")
                    .args(["-m", "tcp", "-t", "loopback", "-L", "1", "-n", "-x", "-J", "bytes_out"])
                    .output()?
            }
        };
        ensure!(output.status.success(), "the system's connection list failed");
        sent_bytes(&String::from_utf8_lossy(&output.stdout))
    }

    /// Drops windows whose process ended or whose pid a newer process holds, and adds new
    /// Studio processes, still without a tag.
    fn follow(&mut self) -> Result<()> {
        let mut listed = self.processes.list()?;
        self.living.retain_mut(|window| {
            let same = listed
                .iter()
                .position(|p| p.pid == window.process.pid && p.start == window.process.start);
            if let Some(index) = same {
                window.process = listed.remove(index);
            }
            same.is_some()
        });
        self.living.extend(listed.into_iter().map(|process| Window {
            tag: String::new(),
            process,
            studio: None,
        }));
        self.living.sort_by_key(|w| w.process.pid);
        Ok(())
    }

    /// Ties each open connector entry without a window to the process that sends its replies.
    fn tie(&mut self, rpc: &mut StudioRpc) -> Result<()> {
        let start = Instant::now();
        let mut studios = rpc.list_studios()?;
        while studios.is_empty() && !self.living.is_empty() && start.elapsed() < SETTLE {
            std::thread::sleep(Duration::from_millis(200));
            studios = rpc.list_studios()?;
        }
        for window in &mut self.living {
            let id = window.studio_id().map(str::to_string);
            window.studio = id.and_then(|id| studios.iter().find(|s| s["id"] == id.as_str()).cloned());
        }
        for studio in studios {
            if self.living.iter().any(|w| w.studio_id() == studio["id"].as_str()) {
                continue;
            }
            match self.owner(rpc, studio["id"].as_str().unwrap_or_default()) {
                Ok(index) => {
                    self.living[index].studio = Some(studio);
                    self.name(index);
                }
                Err(error) => {
                    if is_transport_error(&error) {
                        rpc.reconnect()?;
                    }
                    self.untied.push((studio, format!("{error:#}")));
                }
            }
        }
        Ok(())
    }

    /// The window whose process sends the replies of `studio_id`: it is asked for replies of
    /// one-time random sizes, and the same single process must send that many bytes twice
    /// running. The replies leave nothing in Studio.
    fn owner(&self, rpc: &mut StudioRpc, studio_id: &str) -> Result<usize> {
        ensure!(
            self.living.iter().any(|w| w.studio.is_none()),
            "every Studio process already has another studio_id"
        );
        let state = rpc.call("get_studio_state", json!({}), Some(studio_id))?;
        let (mut order, shown) = sides(&state);
        let has_edit = order[0] == "Edit";
        let mut last = None;
        let mut index = None;
        for _ in 0..ROUNDS {
            let size = FLOOR + u64::from(u32::from_le_bytes(random())) % SPAN;
            let code = format!("return string.rep(\"x\", {size})");
            let before = self.sent()?;
            let reply = loop {
                let arguments = json!({"code": code, "datamodel_type": order[0]});
                match rpc.call("execute_luau", arguments, Some(studio_id)) {
                    Err(error) if !is_transport_error(&error) && order.len() > 1 => {
                        order.remove(0);
                    }
                    other => break other?,
                }
            };
            let sent = senders(&before, &self.sent()?, size);
            ensure!(
                reply.len() as u64 == size,
                "it answered with {} bytes instead of {size}",
                reply.len()
            );
            let hits: Vec<usize> = (0..self.living.len())
                .filter(|i| sent.contains(&self.living[*i].process.pid))
                .collect();
            let hit = if let [one] = hits.as_slice() { Some(*one) } else { None };
            if hit.is_some() && hit == last {
                index = hit;
                break;
            }
            last = hit;
        }
        let Some(index) = index else {
            bail!("no Studio process sent its replies twice running");
        };
        let window = &self.living[index];
        if window.studio.is_some() {
            bail!("its replies leave {}, which has another studio_id", window.tag);
        }
        // A test process shows its own side; any other process has an Edit datamodel.
        let shown = shown.unwrap_or_else(|| "Edit".into());
        let agrees = match window.process.role.as_str() {
            "server" => shown != "Client",
            "client" => shown != "Server",
            _ => has_edit,
        };
        ensure!(
            agrees,
            "its replies leave pid {}, whose role is {}, but it shows {shown}",
            window.process.pid,
            window.process.role
        );
        Ok(index)
    }

    /// Gives the window at `index` its tag.
    fn name(&mut self, index: usize) {
        if !self.living[index].tag.is_empty() {
            return;
        }
        let end = loop {
            let end: String = random()
                .iter()
                .map(|b| ALPHABET[usize::from(*b) % ALPHABET.len()] as char)
                .collect();
            if !self.issued.iter().any(|t| t.ends_with(&end)) {
                break end;
            }
        };
        let tag = format!("{}-{end}", self.living[index].role());
        self.issued.insert(tag.clone());
        self.living[index].tag = tag;
    }

    /// Whether `tag` named a window that has ended.
    pub fn ended(&self, tag: &str) -> bool {
        self.issued.contains(tag) && !self.living.iter().any(|w| w.tag == tag)
    }

    fn why(&self) -> String {
        if let Some(reason) = &self.unreachable {
            return reason.clone();
        }
        if self.untied.is_empty() {
            return "the Studio connector lists no studio_id that is not tied to another window".into();
        }
        let reasons: Vec<String> = self
            .untied
            .iter()
            .map(|(s, why)| format!("{}: {why}", s["id"].as_str().unwrap_or_default()))
            .collect();
        format!("no studio_id could be matched for sure; {}", reasons.join("; "))
    }

    fn place(&self, id: Option<u64>, studio: Option<&Value>) -> Value {
        id.and_then(|id| self.places.get(&id))
            .map(|name| json!(name))
            .unwrap_or_else(|| studio.map_or(Value::Null, |s| s["name"].clone()))
    }

    /// The living windows and the connector entries without one.
    pub fn report(&self) -> Value {
        let windows: Vec<Value> = self
            .living
            .iter()
            .map(|w| {
                let edit = w
                    .process
                    .editpid
                    .and_then(|pid| self.living.iter().find(|e| e.process.pid == pid))
                    .map(|e| e.tag.clone());
                let place_id = w
                    .studio
                    .as_ref()
                    .and_then(|s| s["place_id"].as_u64())
                    .or(w.process.place_id);
                let mut row = json!({
                    "tag": w.tag, "pid": w.process.pid, "role": w.role(),
                    "place": self.place(place_id, w.studio.as_ref()), "place_id": place_id,
                    "studio_id": w.studio_id(), "editpid": w.process.editpid, "edit_tag": edit,
                    "start": w.process.start, "etime": w.process.etime,
                });
                if w.studio.is_none() {
                    row["why"] = json!(self.why());
                }
                row
            })
            .collect();
        let untied: Vec<Value> = self
            .untied
            .iter()
            .map(|(s, why)| json!({"studio_id": s["id"], "name": s["name"], "why": why}))
            .collect();
        json!({"windows": windows, "untied": untied})
    }

    /// Lists the processes again and matches new ones; `connector` runs a job with the
    /// broker's Studio connection.
    pub fn refresh(
        &mut self,
        connector: impl FnOnce(&mut dyn FnMut(&mut StudioRpc) -> Result<()>) -> Result<()>,
    ) -> Result<()> {
        self.follow()?;
        self.untied.clear();
        if self.living.is_empty() {
            return Ok(());
        }
        let asked = connector(&mut |rpc| self.tie(rpc));
        self.unreachable = asked
            .err()
            .map(|error| format!("the Studio connector did not answer: {error:#}"));
        for index in 0..self.living.len() {
            self.name(index);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_sent_bytes_of_loopback_connections() {
        let text = ",bytes_out,\n\
                    StudioMCP.1724,22728731,\n\
                    tcp4 127.0.0.1:13469<->*:*,,\n\
                    tcp4 127.0.0.1:13469<->127.0.0.1:57332,3272606,\n\
                    Google Chrome H.77,2,\n\
                    tcp4 127.0.0.1:600<->127.0.0.1:700,2,\n\
                    RobloxStudio.26945,18254920,\n\
                    tcp4 127.0.0.1:57332<->127.0.0.1:13469,18254920,\n";
        let sent = sent_bytes(text).unwrap();
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[&(26945, "tcp4 127.0.0.1:57332<->127.0.0.1:13469".to_string())], 18254920);
        assert_eq!(sent[&(77, "tcp4 127.0.0.1:600<->127.0.0.1:700".to_string())], 2);
        assert!(sent_bytes("").is_err());
    }

    #[test]
    fn a_sender_must_send_the_size_and_little_more() {
        let at = |a: u64, b: u64| BTreeMap::from([((1, "x".into()), a), ((2, "y".into()), b)]);
        assert_eq!(senders(&at(0, 0), &at(30_152, 63), 30_000), BTreeSet::from([1]));
        assert_eq!(senders(&at(0, 0), &at(29_999, 40_000), 30_000), BTreeSet::new());
        assert_eq!(senders(&at(5, 0), &at(0, 30_000), 30_000), BTreeSet::from([2]));
    }

    #[test]
    fn a_studio_answers_from_edit_unless_it_only_has_a_test_side() {
        let edit = "- Current Studio Mode: Edit\n- Available DataModels: Edit\n- Focused DataModel in the viewport: Edit";
        assert_eq!(sides(edit), (vec!["Edit".into()], None));
        let play = "- Available DataModels: Edit, Client, Server\n- Focused DataModel in the viewport: Client";
        assert_eq!(sides(play), (vec!["Edit".into(), "Client".into()], Some("Client".into())));
        let client = "- Available DataModels: Client\n- Focused DataModel in the viewport: Client";
        assert_eq!(sides(client), (vec!["Client".into()], Some("Client".into())));
    }
}
