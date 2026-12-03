pub(crate) mod frame_mcp;
pub(crate) mod script_mcp;

use anyhow::{anyhow, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ffi::OsString,
};

const LIMIT: u64 = 128 * 1024 * 1024;
#[derive(Clone, Copy, PartialEq)]
enum Coverage {
    Sample,
    Full,
}
impl Coverage {
    fn name(self) -> &'static str {
        if self == Self::Full {
            "full"
        } else {
            "sample"
        }
    }
}
#[derive(Serialize)]
struct Report {
    marker: String,
    coverage: String,
    first: usize,
    last: usize,
    frames: usize,
    scope_average_ms: f64,
    scope_max_ms: f64,
    frame_average_ms: f64,
    frame_max_ms: f64,
    spike_threshold_ms: f64,
    spikes: Vec<(usize, f64)>,
    overflow: usize,
}
fn num(v: &Value) -> Result<f64> {
    v.as_f64()
        .filter(|v| v.is_finite())
        .ok_or_else(|| anyhow!("nonfinite event data"))
}
fn repr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        _ => v.to_string(),
    }
}
fn analyze(
    data: &Value,
    place: &str,
    markers: &[String],
    mode: Coverage,
    minimum: i64,
    expected: Option<usize>,
    spike: f64,
    run: Option<&str>,
) -> Result<Vec<Report>> {
    if repr(&data["GeneralInfo"]["PlaceId"]) != place {
        return Err(anyhow!("wrong place"));
    }
    if minimum < 1 || !spike.is_finite() || spike <= 0.0 {
        return Err(anyhow!("invalid window bounds"));
    }
    if markers.is_empty() || markers.iter().collect::<HashSet<_>>().len() != markers.len() {
        return Err(anyhow!("unique workload markers required"));
    }
    if mode == Coverage::Full && !expected.is_some_and(|v| (1..=100000).contains(&v)) {
        return Err(anyhow!("expected frame count must be 1..100000"));
    }
    let runs: HashSet<&str> = markers
        .iter()
        .filter_map(|m| {
            let mut p = m.split('/');
            if p.next() == Some("Harness") {
                let r = p.next()?;
                p.next()?;
                Some(r)
            } else {
                None
            }
        })
        .collect();
    if runs.len() > 1 {
        return Err(anyhow!("different run windows"));
    }
    let run = run
        .filter(|s| !s.is_empty())
        .or_else(|| runs.iter().next().copied());
    let available = data
        .get("RunId")
        .or_else(|| data["GeneralInfo"].get("RunId"));
    if let (Some(r), Some(v)) = (run, available) {
        if !v.is_null() && repr(v) != r {
            return Err(anyhow!("wrong run identity"));
        }
    }
    if let Some(r) = run {
        if markers
            .iter()
            .any(|m| m.starts_with("Harness/") && !m.starts_with(&format!("Harness/{r}/")))
        {
            return Err(anyhow!("marker run mismatch"));
        }
    }
    let frames = data["Frames"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| anyhow!("unsupported viewer data"))?;
    let timers = data["TimerInfo"]
        .as_array()
        .ok_or_else(|| anyhow!("unsupported viewer data"))?;
    let names: HashMap<String, String> = timers
        .iter()
        .map(|t| {
            (
                t["id"].to_string(),
                t["name"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect();
    let mut selected: Vec<BTreeMap<usize, Vec<f64>>> =
        markers.iter().map(|_| BTreeMap::new()).collect();
    let mut indices: Vec<Vec<(usize, usize)>> = markers.iter().map(|_| Vec::new()).collect();
    for (index, frame) in frames.iter().enumerate() {
        if let Some(threads) = frame["tt"].as_array() {
            for (thread, types) in threads.iter().enumerate() {
                if data["ThreadGpu"][thread] == true || frame["cpu_partial"] == true {
                    continue;
                }
                let types = types
                    .as_array()
                    .ok_or_else(|| anyhow!("incomplete event arrays"))?;
                let ids = frame["ti"]
                    .get(thread)
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("incomplete event arrays"))?;
                let times = frame["ts"]
                    .get(thread)
                    .and_then(Value::as_array)
                    .ok_or_else(|| anyhow!("incomplete event arrays"))?;
                if types.len() != ids.len() || types.len() != times.len() {
                    return Err(anyhow!("incomplete event arrays"));
                }
                let mut stack: Vec<(String, f64, Vec<usize>, String)> = Vec::new();
                for ((kind, id), time) in types.iter().zip(ids).zip(times) {
                    let Some(kind) = kind.as_i64() else { continue };
                    if kind != 0 && kind != 1 {
                        continue;
                    }
                    let instant = num(time)?;
                    let key = id.to_string();
                    let name = names.get(&key).map(String::as_str).unwrap_or("");
                    let matches: Vec<usize> = markers
                        .iter()
                        .enumerate()
                        .filter_map(|(i, m)| {
                            if name == m
                                || name
                                    .strip_prefix(m.as_str())
                                    .is_some_and(|s| s.starts_with('/'))
                            {
                                Some(i)
                            } else {
                                None
                            }
                        })
                        .collect();
                    if kind == 1 {
                        stack.push((key, instant, matches, name.to_owned()));
                        continue;
                    }
                    let Some((start, begin, old, start_name)) = stack.pop() else {
                        if !matches.is_empty() {
                            return Err(anyhow!("partial workload scope"));
                        }
                        continue;
                    };
                    if start != key {
                        if !matches.is_empty() || !old.is_empty() {
                            return Err(anyhow!("mismatched workload scope"));
                        }
                        continue;
                    }
                    for m in old {
                        if frame["paused"] == true || frame["incomplete"] == true || instant < begin
                        {
                            return Err(anyhow!("incomplete workload frame"));
                        }
                        selected[m].entry(index).or_default().push(instant - begin);
                        let suffix = start_name[markers[m].len()..].trim_matches('/');
                        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
                            if let Ok(v) = suffix.parse() {
                                indices[m].push((index, v));
                            }
                        }
                    }
                }
                if stack.iter().any(|x| !x.2.is_empty()) {
                    return Err(anyhow!("partial workload scope"));
                }
            }
        }
    }
    let mut reports = Vec::new();
    for (m, observations) in selected.iter().enumerate() {
        let active: Vec<usize> = observations.keys().copied().collect();
        if active.is_empty() {
            return Err(anyhow!("workload marker absent: {}", markers[m]));
        }
        let first = active[0];
        let last = *active.last().unwrap();
        if active.len() < minimum as usize || last - first + 1 != active.len() {
            return Err(anyhow!("insufficient or discontinuous coverage"));
        }
        if mode == Coverage::Full {
            let expected = expected.unwrap();
            if indices[m].len() != expected
                || active.len() != expected
                || indices[m].iter().zip(&active).enumerate().any(
                    |(i, ((frame, ordinal), active_frame))| {
                        frame != active_frame || *ordinal != i + 1
                    },
                )
            {
                return Err(anyhow!(
                    "partial capture; full measurement requires one ordered marker index per frame"
                ));
            }
        }
        let mut idx: Vec<_> = indices[m].iter().map(|(_, ordinal)| *ordinal).collect();
        idx.sort_unstable();
        if !idx.is_empty()
            && idx
                .iter()
                .enumerate()
                .any(|(i, n)| idx[0].checked_add(i) != Some(*n))
        {
            return Err(anyhow!("duplicate or missing workload indices"));
        }
        let mut costs = Vec::new();
        let mut periods = Vec::new();
        let mut spikes = Vec::new();
        let mut count: usize = 0;
        for &i in &active {
            let duration = num(&frames[i]["frameend"])? - num(&frames[i]["framestart"])?;
            if duration <= 0.0 {
                return Err(anyhow!("invalid frame interval"));
            }
            periods.push(duration);
            costs.push(observations[&i].iter().sum::<f64>());
            if duration > spike {
                count += 1;
                if spikes.len() < 256 {
                    spikes.push((i, duration));
                }
            }
        }
        reports.push(Report {
            marker: markers[m].clone(),
            coverage: mode.name().into(),
            first,
            last,
            frames: active.len(),
            scope_average_ms: costs.iter().sum::<f64>() / costs.len() as f64,
            scope_max_ms: costs.iter().copied().fold(0.0, f64::max),
            frame_average_ms: periods.iter().sum::<f64>() / periods.len() as f64,
            frame_max_ms: periods.iter().copied().fold(0.0, f64::max),
            spike_threshold_ms: spike,
            spikes,
            overflow: count.saturating_sub(256),
        });
    }
    Ok(reports)
}
const HARNESS: &str = r#"-- luau_hotspot harness: run through execute_luau in play mode; the console
-- echo between the sentinels is the raw JSON capture. GATE5-clean: no Source
-- writes, no script construction.
local SPS = game:GetService("ScriptProfilerService")
local captured = nil
local connection
connection = SPS.OnNewData:Connect(function(player, jsonString)
	captured = jsonString
end)
SPS:{start}({frequency})
task.wait({seconds})
SPS:{stop}()
SPS:{request}()
local deadline = os.clock() + 5
while captured == nil and os.clock() < deadline do
	task.wait(0.1)
end
connection:Disconnect()
if captured == nil then
	print("<<HOTSPOT-NONE {side} - no data returned; is play mode running?>>")
else
	print("<<HOTSPOT {side}")
	print(captured)
	print("HOTSPOT>>")
end
"#;
fn hotspot(args: &[OsString]) -> Result<i32> {
    let a: Vec<String> = args
        .iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    if a.first().is_some_and(|s| s == "--emit-harness") {
        let side = a.get(1).map(String::as_str).unwrap_or("server");
        let mut seconds = 3.0_f64;
        let mut frequency = 1000_i64;
        for pair in a.windows(2) {
            if pair[0] == "--seconds" {
                seconds = pair[1].parse()?;
            }
            if pair[0] == "--frequency" {
                frequency = pair[1].parse::<i64>()?.clamp(1, 10000);
            }
        }
        let sides: Vec<&str> = if side == "both" {
            vec!["server", "client"]
        } else {
            vec![side]
        };
        for side in sides {
            let server = side == "server";
            let mut body = HARNESS
                .replace(
                    "{start}",
                    if server { "ServerStart" } else { "ClientStart" },
                )
                .replace("{stop}", if server { "ServerStop" } else { "ClientStop" })
                .replace(
                    "{request}",
                    if server {
                        "ServerRequestData"
                    } else {
                        "ClientRequestData"
                    },
                )
                .replace("{frequency}", &frequency.to_string())
                .replace("{seconds}", &format!("{seconds:?}"))
                .replace("{side}", side);
            if !server {
                body = body
                    .replace(
                        "SPS:ClientStart(",
                        "SPS:ClientStart(game:GetService(\"Players\"):GetPlayers()[1], ",
                    )
                    .replace(
                        "SPS:ClientStop()",
                        "SPS:ClientStop(game:GetService(\"Players\"):GetPlayers()[1])",
                    )
                    .replace(
                        "SPS:ClientRequestData()",
                        "SPS:ClientRequestData(game:GetService(\"Players\"):GetPlayers()[1])",
                    );
            }
            println!("{body}");
        }
        return Ok(0);
    }
    println!("Usage: harness profile luau --emit-harness server|client|both [--seconds N] [--frequency HZ]");
    Ok(if a.is_empty() { 0 } else { 2 })
}
pub fn run(args: &[OsString]) -> Result<i32> {
    let Some((family, rest)) = args.split_first() else {
        return Err(anyhow!("profile requires luau or results"));
    };
    let family = family.to_string_lossy();
    match family.as_ref() {
        "luau" => match hotspot(rest) {
            Ok(c) => Ok(c),
            Err(e) => {
                eprintln!("luau_hotspot: CRASH {e} - nothing was analyzed");
                Ok(2)
            }
        },
        "results" => crate::buffer::run(rest),
        _ => Err(anyhow!("unknown profile command '{family}'")),
    }
}

const SCOPE_REFERENCE: &str = "tools/frame_census/reference/ALL-SCOPES.md";
const SCOPES: &str = include_str!("../tools/frame_census/reference/ALL-SCOPES.md");

fn scope_label_matches(label: &str, heading: &str) -> bool {
    fn normalize(value: &str) -> &str {
        let value = value.trim_matches('`').trim_start_matches('$');
        value.strip_suffix("()").unwrap_or(value)
    }
    let label = normalize(label);
    heading.split(" / ").any(|part| {
        let part = normalize(part);
        part == label
            || part
                .strip_suffix("*Name*")
                .is_some_and(|prefix| label.starts_with(prefix) && label.len() > prefix.len())
    })
}

pub fn scope_lookup(scope: &str) -> Option<Value> {
    let mut category = "";
    let mut lines = SCOPES.lines();
    while let Some(line) = lines.next() {
        if let Some(group) = line.strip_prefix("# ") {
            category = group.split_once(" — ").map_or(group, |(_, name)| name);
            continue;
        }
        let description = if let Some(heading) = line
            .strip_prefix("### ")
            .or_else(|| line.strip_prefix("## "))
            .filter(|heading| scope_label_matches(scope, heading))
        {
            let body = lines
                .by_ref()
                .take_while(|line| {
                    let line = line.trim();
                    line != "---" && !line.starts_with('#') && !line.starts_with('<')
                })
                .collect::<Vec<_>>()
                .join("\n");
            let body = body.trim();
            if body.is_empty() {
                heading.to_owned()
            } else {
                body.to_owned()
            }
        } else if let Some((_, description)) = line
            .strip_prefix("- `")
            .and_then(|line| line.split_once("` — "))
            .filter(|(label, _)| scope_label_matches(scope, label))
        {
            description.to_owned()
        } else {
            continue;
        };
        return Some(
            json!({"category":category, "description":description, "source":SCOPE_REFERENCE}),
        );
    }
    None
}
