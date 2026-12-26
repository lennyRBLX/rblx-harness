//! `studio session network`: added delay, jitter and loss on the clients of a running test, set
//! through Studio's network settings in each client window and measured by the player's ping.
use super::{ask, connect, print, refuse, targets, Side, Target, WindowNames};
use crate::studio_link::StudioRpc;
use anyhow::{ensure, Result};
use clap::Parser;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// Time between two ping readings of a window.
const SAMPLE: Duration = Duration::from_millis(500);
/// Readings that must agree before a ping counts as settled.
const AGREEING: usize = 4;
/// Milliseconds a settled ping may lie above what the added delay explains.
const SLACK_MS: f64 = 50.0;

#[derive(Parser)]
#[command(name = "studio session network")]
pub(super) struct NetworkArgs {
    #[command(flatten)]
    names: WindowNames,
    /// Milliseconds added each way, 0 to 500, the most Studio takes; the ping grows by twice as
    /// much. Giving any of the three sets all of them, and one left out becomes 0.
    #[arg(long)]
    delay: Option<f64>,
    /// Milliseconds the delay varies by each way, 0 to 1000.
    #[arg(long)]
    jitter: Option<f64>,
    /// Percent of packets dropped each way, 0 to 0.5.
    #[arg(long)]
    loss: Option<f64>,
    /// Put back what each window had before its first change.
    #[arg(long, conflicts_with_all = ["delay", "jitter", "loss"])]
    reset: bool,
    /// Seconds the ping may take to settle.
    #[arg(long, default_value_t = 30)]
    settle: u64,
    #[arg(long, hide = true)]
    mcp_cmd: Option<String>,
}

/// One direction of a window's settings as replies show it.
fn direction(settings: &Value, name: &str) -> Value {
    let read = |field: &str| {
        let value = settings[format!("{name}Network{field}")].as_f64().unwrap_or_default();
        // Studio keeps 32-bit floats; three decimals hide their tails.
        json!((value * 1000.0).round() / 1000.0)
    };
    json!({"delay_ms": read("MinDelayMs"), "jitter_ms": read("JitterMs"), "loss_percent": read("LossPercent")})
}

/// The sum of one setting over both directions.
fn both_ways(settings: &Value, field: &str) -> f64 {
    let read = |name: &str| settings[format!("{name}Network{field}")].as_f64().unwrap_or_default();
    read("Inbound") + read("Outbound")
}

/// One client window, its settings and its ping readings since the change.
struct Client {
    target: Target,
    settings: Value,
    changed: bool,
    before_ms: f64,
    /// Where the added delay puts a settled ping.
    range: (f64, f64),
    readings: Vec<f64>,
    seconds: Option<f64>,
}

impl Client {
    fn new(target: &Target, reply: &Value) -> Self {
        let ping = reply["ping_ms"].as_f64().unwrap_or_default();
        let (before, now) = (&reply["before"], &reply["now"]);
        let own = (ping - both_ways(before, "MinDelayMs")).max(0.0);
        let delay = both_ways(now, "MinDelayMs");
        let mut target = target.clone();
        target.player = reply["player"].as_str().map(str::to_string);
        Self {
            target,
            settings: now.clone(),
            changed: reply["changed"] == true,
            before_ms: ping,
            range: (0.9 * delay, own + delay + both_ways(now, "JitterMs") + SLACK_MS),
            readings: Vec::new(),
            seconds: None,
        }
    }

    fn mean(&self) -> f64 {
        let last = &self.readings[self.readings.len().saturating_sub(AGREEING)..];
        last.iter().sum::<f64>() / last.len().max(1) as f64
    }

    /// Whether the last readings agree with each other and with the added delay.
    fn settled(&self) -> bool {
        if self.readings.len() < AGREEING {
            return false;
        }
        let last = &self.readings[self.readings.len() - AGREEING..];
        let (low, high) = last.iter().fold((f64::MAX, f64::MIN), |(l, h), r| (l.min(*r), h.max(*r)));
        let mean = self.mean();
        let spread = (0.1 * mean).max(both_ways(&self.settings, "JitterMs")).max(5.0);
        high - low <= spread && (self.range.0..=self.range.1).contains(&mean)
    }

    fn row(&self) -> Value {
        let tenth = |value: f64| (value * 10.0).round() / 10.0;
        let mut row = self.target.row();
        row["inbound"] = direction(&self.settings, "Inbound");
        row["outbound"] = direction(&self.settings, "Outbound");
        if self.readings.is_empty() {
            row["ping_ms"] = json!(tenth(self.before_ms));
        } else {
            row["ping_ms"] = json!(tenth(self.mean()));
            row["ping_before_ms"] = json!(tenth(self.before_ms));
            row["settled_after_s"] = json!(self.seconds.map(tenth));
        }
        row
    }
}

/// Runs `studio session network` and returns its exit code.
pub(super) fn run(a: NetworkArgs) -> Result<i32> {
    for (name, value, most) in [("delay", a.delay, 500.0), ("jitter", a.jitter, 1000.0), ("loss", a.loss, 0.5)] {
        ensure!(value.is_none_or(|v| (0.0..=most).contains(&v)), "--{name} must be 0 to {most}");
    }
    let set = (a.delay.is_some() || a.jitter.is_some() || a.loss.is_some()).then(|| {
        let mut values = json!({});
        for way in ["Inbound", "Outbound"] {
            for (field, value) in [("MinDelayMs", a.delay), ("JitterMs", a.jitter), ("LossPercent", a.loss)] {
                values[format!("{way}Network{field}")] = json!(value.unwrap_or(0.0));
            }
        }
        values
    });
    let mut rpc = connect(a.mcp_cmd.as_deref())?;
    let (clients, _) = match targets(&mut rpc, &a.names, Some(Side::Client), false)? {
        Ok(found) => found,
        Err(code) => return Ok(code),
    };
    if let Some(other) = clients.iter().find(|t| t.side != Side::Client) {
        return Ok(refuse("refused", json!({"cause": "not-client", "window": other.row(),
            "detail": "network conditions act in client windows; name those, or the Edit window for all of them"})));
    }
    let began = Instant::now();
    let mut found = Vec::new();
    for target in &clients {
        let reply = ask(&mut rpc, target, json!({"op": "network", "set": set, "reset": a.reset}))?;
        if let Some(wanted) = &set {
            let differs = |(name, value): (&String, &Value)| {
                let (want, got) = (value.as_f64().unwrap_or(0.0), reply["now"][name].as_f64().unwrap_or(-1.0));
                (want - got).abs() > 0.001 * want.max(1.0)
            };
            if wanted.as_object().is_some_and(|w| w.iter().any(differs)) {
                return Ok(refuse("refused", json!({"cause": "not-applied", "window": target.row(),
                    "wanted": wanted, "found": reply["now"]})));
            }
        }
        found.push(Client::new(target, &reply));
    }
    let print_rows = |status: &str, found: &[Client]| {
        print(json!({"status": status, "windows": found.iter().map(Client::row).collect::<Vec<_>>()}));
    };
    if set.is_none() && !(a.reset && found.iter().any(|c| c.changed)) {
        print_rows(if a.reset { "nothing-set" } else { "read" }, &found);
        return Ok(0);
    }
    let deadline = began + Duration::from_secs(a.settle);
    loop {
        std::thread::sleep(SAMPLE);
        for client in &mut found {
            let reply = ask(&mut rpc, &client.target, json!({"op": "network"}))?;
            client.readings.push(reply["ping_ms"].as_f64().unwrap_or_default());
            client.seconds = if client.settled() {
                client.seconds.or(Some(began.elapsed().as_secs_f64()))
            } else {
                None
            };
        }
        if found.iter().all(|c| c.seconds.is_some()) {
            print_rows("settled", &found);
            return Ok(0);
        }
        if Instant::now() >= deadline {
            print_rows("unsettled", &found);
            return Ok(2);
        }
    }
}

/// Puts back the settings that `studio session network` changed in the clients among `windows`.
/// Returns one row for each window it reset or could not reach.
pub(super) fn reset_changed(rpc: &mut StudioRpc, windows: &[Target]) -> Vec<Value> {
    let mut rows = Vec::new();
    for window in windows.iter().filter(|w| w.side == Side::Client) {
        let mut row = window.row();
        match ask(rpc, window, json!({"op": "network", "reset": true})) {
            Ok(reply) if reply["changed"] == true => row["reset"] = json!(true),
            Ok(_) => continue,
            Err(error) => {
                row["reset"] = json!(false);
                row["detail"] = json!(format!("{error:#}"));
            }
        }
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(delay: f64, jitter: f64) -> Value {
        json!({"InboundNetworkMinDelayMs": delay, "OutboundNetworkMinDelayMs": delay,
               "InboundNetworkJitterMs": jitter, "OutboundNetworkJitterMs": jitter,
               "InboundNetworkLossPercent": 0.30000001192092896, "OutboundNetworkLossPercent": 0.0})
    }

    fn client(before: Value, now: Value, ping: f64) -> Client {
        let target = Target::new("c", None, Side::Client);
        Client::new(&target, &json!({"before": before, "now": now, "ping_ms": ping, "player": "Player1"}))
    }

    #[test]
    fn a_ping_settles_where_the_added_delay_puts_it() {
        let mut up = client(settings(0.0, 0.0), settings(100.0, 0.0), 20.0);
        up.readings = vec![20.0; 6];
        assert!(!up.settled(), "the old ping is steady but too low");
        up.readings.extend([180.0, 200.0, 215.0, 219.0]);
        assert!(!up.settled(), "still climbing");
        up.readings.extend([221.0, 220.0, 222.0]);
        assert!(up.settled());
        // Back down: the old ping is steady but above what is left.
        let mut down = client(settings(100.0, 0.0), settings(0.0, 0.0), 220.0);
        down.readings = vec![220.0; 4];
        assert!(!down.settled());
        down.readings = vec![22.0; 4];
        assert!(down.settled());
        assert_eq!(down.row()["inbound"]["loss_percent"], 0.3);
    }
}
