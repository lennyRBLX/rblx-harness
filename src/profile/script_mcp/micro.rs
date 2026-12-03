use super::{clip, render_flamegraph, FlameBar};
use crate::profile::frame_mcp::{captured, interval, load_viewer};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

const MAX_EVENTS: usize = 4_000_000;
const MAX_PENDING: usize = 250_000;
const MAX_PATHS: usize = 250_000;
const MAX_LANES: usize = 4096;
const MAX_ROWS: usize = 32;

// The export can cut through a running stack at either boundary. Keep one open
// root's spans until its ancestry is known; promote complete children of a cut
// scope to observed roots and never assign a duration to the partial parent.
struct Span {
    timer: u64,
    parent: Option<usize>,
    start: f64,
    duration: Option<f64>,
    children_ms: f64,
}

struct Node {
    timer: u64,
    parent: Option<usize>,
    depth: usize,
    inclusive_ms: f64,
    self_ms: f64,
    calls: usize,
}

#[derive(Default)]
struct Lane {
    active: Vec<usize>,
    pending: Vec<Span>,
    paths: HashMap<(Option<usize>, u64), usize>,
    nodes: Vec<Node>,
    covered_ms: f64,
    calls: usize,
    unmatched_exits: usize,
    incomplete_entries: usize,
    promoted_roots: usize,
    last: Option<f64>,
}

impl Lane {
    fn event(&mut self, kind: u64, timer: u64, time: f64, paths_left: &mut usize) -> Result<()> {
        ensure!(
            self.last.is_none_or(|last| time >= last),
            "unordered thread event timestamps"
        );
        self.last = Some(time);
        if kind == 1 {
            ensure!(
                self.pending.len() < MAX_PENDING,
                "too many events in one open scope"
            );
            let parent = self.active.last().copied();
            self.active.push(self.pending.len());
            self.pending.push(Span {
                timer,
                parent,
                start: time,
                duration: None,
                children_ms: 0.,
            });
        } else if let Some(&id) = self
            .active
            .last()
            .filter(|&&id| self.pending[id].timer == timer)
        {
            self.active.pop();
            let duration = time - self.pending[id].start;
            ensure!(duration.is_finite(), "invalid scope duration");
            self.pending[id].duration = Some(duration);
            if let Some(&parent) = self.active.last() {
                self.pending[parent].children_ms += duration;
            } else {
                self.flush(paths_left)?;
            }
        } else {
            self.unmatched_exits += 1;
            self.flush(paths_left)?;
        }
        Ok(())
    }

    fn flush(&mut self, paths_left: &mut usize) -> Result<()> {
        self.incomplete_entries += self.active.len();
        self.active.clear();
        let mut ids = Vec::with_capacity(self.pending.len());
        for span in self.pending.drain(..) {
            let Some(duration) = span.duration else {
                ids.push(None);
                continue;
            };
            let parent: Option<usize> = span.parent.and_then(|parent| ids[parent]);
            if parent.is_none() {
                self.covered_ms += duration;
                self.promoted_roots += usize::from(span.parent.is_some());
            }
            let key = (parent, span.timer);
            let id = if let Some(&id) = self.paths.get(&key) {
                id
            } else {
                let depth = parent.map_or(1, |p| self.nodes[p].depth + 1);
                ensure!(
                    *paths_left > 0,
                    "too many distinct MicroProfiler scope paths"
                );
                *paths_left -= 1;
                let id = self.nodes.len();
                self.nodes.push(Node {
                    timer: span.timer,
                    parent,
                    depth,
                    inclusive_ms: 0.,
                    self_ms: 0.,
                    calls: 0,
                });
                self.paths.insert(key, id);
                id
            };
            let node = &mut self.nodes[id];
            node.inclusive_ms += duration;
            node.self_ms += (duration - span.children_ms).max(0.);
            node.calls += 1;
            self.calls += 1;
            ids.push(Some(id));
        }
        ensure!(self.covered_ms.is_finite(), "total thread time overflow");
        Ok(())
    }

    fn partial(&self) -> Value {
        json!({"incomplete_entries":self.incomplete_entries,"unmatched_exits":self.unmatched_exits,
            "completed_roots_with_incomplete_parent":self.promoted_roots})
    }
}

fn event_table<'a>(frame: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    frame[key]
        .as_array()
        .with_context(|| format!("missing or invalid frame event array {key}"))
}

fn lane_kind(data: &Value, lane: usize) -> Result<&'static str> {
    match data["ThreadGpu"][lane].as_bool() {
        Some(true) => Ok("gpu"),
        Some(false) => Ok("cpu"),
        None => anyhow::bail!("invalid viewer GPU flag for thread {lane}"),
    }
}

fn lane_name(data: &Value, lane: usize) -> String {
    data["ThreadNames"]
        .get(lane)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clip(s, 120))
        .unwrap_or_else(|| format!("Thread {lane}"))
}

fn frame_id(frame: &Value, key: &str) -> Result<Option<u64>> {
    frame
        .get(key)
        .map(|id| id.as_u64().with_context(|| format!("invalid {key}")))
        .transpose()
}

fn consecutive(previous: Option<u64>, current: Option<u64>) -> bool {
    match (previous, current) {
        (Some(a), Some(b)) => a.checked_add(1) == Some(b),
        (None, None) => true,
        _ => false,
    }
}

fn decode(data: &Value) -> Result<Vec<Lane>> {
    let mut lanes = Vec::<Lane>::new();
    let mut paths_left = MAX_PATHS;
    let mut events = 0;
    let mut last_end = None;
    let mut last_frame = None;
    let mut last_absolute = None;
    for key in ["ThreadNames", "ThreadGpu"] {
        if let Some(meta) = data.get(key) {
            ensure!(
                meta.as_array().is_some_and(|v| v.len() <= MAX_LANES),
                "invalid {key} thread table"
            );
        }
    }
    for (index, frame) in captured(data)?.iter().enumerate() {
        let (start, end) = interval(frame, index)?;
        if frame["cpu_partial"] == true || frame["incomplete"] == true || frame["paused"] == true {
            for lane in &mut lanes {
                lane.flush(&mut paths_left)?;
            }
            last_end = None;
            continue;
        }
        let id = frame_id(frame, "frame_id")?;
        let absolute = frame_id(frame, "absolute_frame_id")?;
        // A continuous timeline alone doesn't establish adjacent frames.
        if last_end.is_some_and(|last: f64| {
            (start - last).abs() > 0.000_001
                || !consecutive(last_frame, id)
                || !consecutive(last_absolute, absolute)
        }) {
            for lane in &mut lanes {
                lane.flush(&mut paths_left)?;
            }
        }
        last_end = Some(end);
        last_frame = id;
        last_absolute = absolute;
        let (kinds, ids, times) = (
            event_table(frame, "tt")?,
            event_table(frame, "ti")?,
            event_table(frame, "ts")?,
        );
        ensure!(
            kinds.len() == ids.len() && kinds.len() == times.len() && kinds.len() <= MAX_LANES,
            "inconsistent frame thread tables"
        );
        if kinds.len() > lanes.len() {
            lanes.resize_with(kinds.len(), Lane::default);
        }
        for (i, ((kinds, ids), times)) in kinds.iter().zip(ids).zip(times).enumerate() {
            let kinds = kinds.as_array().context("invalid thread event kinds")?;
            let ids = ids.as_array().context("invalid thread event IDs")?;
            let times = times.as_array().context("invalid thread event times")?;
            ensure!(
                kinds.len() == ids.len() && ids.len() == times.len(),
                "inconsistent thread event arrays"
            );
            events += kinds.len();
            ensure!(
                events <= MAX_EVENTS,
                "MicroProfiler capture exceeds event limit"
            );
            if lane_kind(data, i)? == "gpu" {
                continue;
            }
            for ((kind, id), time) in kinds.iter().zip(ids).zip(times) {
                let kind = kind.as_u64().context("invalid event kind")?;
                // Metadata entries can store a non-time value in the timestamp array.
                if kind > 1 {
                    continue;
                }
                let id = id.as_u64().context("invalid timer ID")?;
                let time = time
                    .as_f64()
                    .filter(|v| v.is_finite())
                    .context("invalid timed event timestamp")?;
                lanes[i].event(kind, id, time, &mut paths_left)?;
            }
        }
    }
    for lane in &mut lanes {
        lane.flush(&mut paths_left)?;
    }
    Ok(lanes)
}

fn timer_name(timers: &HashMap<u64, &str>, id: u64) -> String {
    timers
        .get(&id)
        .map(|s| clip(s, 120))
        .unwrap_or_else(|| format!("Timer {id}"))
}

fn ranked_paths(lane: &Lane, timers: &HashMap<u64, &str>) -> Vec<Value> {
    let mut order: Vec<_> = (0..lane.nodes.len()).collect();
    order.sort_by(|&a, &b| {
        lane.nodes[b]
            .self_ms
            .total_cmp(&lane.nodes[a].self_ms)
            .then(
                lane.nodes[b]
                    .inclusive_ms
                    .total_cmp(&lane.nodes[a].inclusive_ms),
            )
            .then(a.cmp(&b))
    });
    order.into_iter().take(MAX_ROWS).map(|id| {
        let node = &lane.nodes[id];
        let mut path = Vec::new();
        let mut next = Some(id);
        while let Some(i) = next.filter(|_| path.len() < 12) {
            let n = &lane.nodes[i];
            path.push(json!({"timer_id":n.timer,"name":timer_name(timers,n.timer)}));
            next = n.parent;
        }
        path.reverse();
        json!({"timer_id":node.timer,"name":timer_name(timers,node.timer),"calls":node.calls,
            "inclusive_ms":node.inclusive_ms,"self_ms":node.self_ms,"omitted_ancestors":node.depth-path.len(),"path":path})
    }).collect()
}

pub(crate) fn microprofiler_flamegraph(
    root: &Path,
    path: &str,
    thread: Option<usize>,
) -> Result<(Value, Vec<u8>)> {
    let data = load_viewer(root, path)?;
    let lanes = decode(&data)?;
    let mut ranked = Vec::new();
    for (i, lane) in lanes.iter().enumerate() {
        if lane_kind(&data, i)? != "gpu" {
            ranked.push((i, lane));
        }
    }
    ranked.sort_by(|(i, a), (j, b)| b.covered_ms.total_cmp(&a.covered_ms).then(i.cmp(j)));
    let selected = match thread {
        Some(i) => {
            ensure!(i < lanes.len(), "thread index outside captured range");
            ensure!(
                lane_kind(&data, i)? != "gpu",
                "selected thread is a GPU lane"
            );
            i
        }
        None => {
            ranked
                .first()
                .context("capture contains no observed CPU threads")?
                .0
        }
    };
    let mut timers = HashMap::new();
    if let Some(info) = data.get("TimerInfo") {
        let entries = info.as_array().context("invalid TimerInfo table")?;
        ensure!(
            entries.len() <= super::MAX_NODES,
            "too many MicroProfiler timer definitions"
        );
        for entry in entries {
            if let (Some(id), Some(name)) = (entry["id"].as_u64(), entry["name"].as_str()) {
                timers.insert(id, name);
            }
        }
    }
    let lane = &lanes[selected];
    let name = lane_name(&data, selected);
    let levels = lane.nodes.iter().map(|n| n.depth + 1).max().unwrap_or(0);
    let scale = if lane.covered_ms > 0. {
        lane.covered_ms
    } else {
        1.
    };
    let mut next_root = 0.;
    // Each parent precedes its children and reserves their positions in encounter order.
    let mut next_child = vec![0.; lane.nodes.len()];
    let root_bar = (lane.covered_ms > 0.).then(|| FlameBar {
        depth: 0,
        start_fraction: 0.,
        end_fraction: 1.,
        label: name.clone(),
        color_id: None,
    });
    let bars = lane.nodes.iter().enumerate().map(|(i, n)| {
        let cursor = n.parent.map_or(&mut next_root, |p| &mut next_child[p]);
        let start = *cursor;
        *cursor += n.inclusive_ms;
        next_child[i] = start;
        FlameBar {
            depth: n.depth,
            start_fraction: start / scale,
            end_fraction: (start + n.inclusive_ms) / scale,
            label: timer_name(&timers, n.timer),
            color_id: Some(n.timer as usize),
        }
    });
    let subtitle = format!(
        "{}   |   {:.3} ms in complete root scopes   |   {} calls",
        clip(&name, 44),
        lane.covered_ms,
        lane.calls
    );
    let (image,png) = render_flamegraph("MicroProfiler scope flamegraph",&subtitle,
        "Read upward from this thread. Width shows inclusive elapsed scope time, aggregated by call path.",levels,
        (lane.covered_ms == 0.).then_some("No positive-duration complete scopes on this thread"),root_bar.into_iter().chain(bars))?;
    let threads:Vec<_> = ranked.iter().take(MAX_ROWS).map(|(i,lane)| {
        json!({"thread":i,"name":lane_name(&data,*i),"kind":lane_kind(&data,*i).unwrap_or("unknown"),
            "covered_ms":lane.covered_ms,"completed_scope_count":lane.calls,"partial_scopes":lane.partial()})
    }).collect();
    let meta = json!({"format":"microprofiler","data_source":"Roblox MicroProfiler timed scope enter/exit events",
        "time_unit":"milliseconds","selected_thread":selected,"thread_name":name,"thread_kind":lane_kind(&data,selected)?,
        "covered_ms":lane.covered_ms,"completed_scope_count":lane.calls,"partial_scopes":lane.partial(),
        "top_scopes":ranked_paths(lane,&timers),"omitted_scope_paths":lane.nodes.len().saturating_sub(MAX_ROWS),
        "threads":threads,"omitted_thread_summaries":ranked.len().saturating_sub(MAX_ROWS),
        "excluded_gpu_threads":lanes.len()-ranked.len(),
        "excluded_frames":captured(&data)?.iter().filter(|frame|
            frame["cpu_partial"] == true || frame["incomplete"] == true || frame["paused"] == true
        ).count(),
        "image":image});
    Ok((meta, png))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Cursor};

    const FIXTURE: &str = include_str!("../../../tests/fixtures/microprofiler-stacks.json");

    #[test]
    fn thread_flamegraph_groups_complete_nested_scopes_across_frames() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(root.join("capture.json"), FIXTURE).unwrap();
        let (meta, png) = microprofiler_flamegraph(&root, "capture.json", None).unwrap();
        assert_eq!(meta["selected_thread"], 0);
        assert_eq!(meta["covered_ms"], 14.);
        assert_eq!(meta["completed_scope_count"], 5);
        assert_eq!(meta["excluded_gpu_threads"], 1);
        assert_eq!(
            meta["partial_scopes"],
            json!({"unmatched_exits":1,"incomplete_entries":1,"completed_roots_with_incomplete_parent":1})
        );
        let nodes = meta["top_scopes"].as_array().unwrap();
        let parent = &nodes[0];
        assert_eq!(parent["name"], "Update");
        assert_eq!(parent["calls"], 2);
        assert_eq!(parent["inclusive_ms"], 13.);
        assert_eq!(parent["self_ms"], 10.);
        assert_eq!(
            nodes[1]["path"],
            json!([{"timer_id":0,"name":"Update"},{"timer_id":2,"name":"Write"}])
        );
        assert_eq!(nodes[1]["inclusive_ms"], 2.);
        assert_eq!(
            nodes[2]["path"],
            json!([{"timer_id":0,"name":"Update"},{"timer_id":1,"name":"Read"}])
        );
        assert_eq!(nodes[3]["path"], json!([{"timer_id":1,"name":"Read"}]));
        assert_eq!(meta["image"]["drawn_nodes"], 5);
        let mut reader = png::Decoder::new(Cursor::new(&png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(info.width as usize, super::super::WIDTH);
        assert_eq!(info.color_type, png::ColorType::Rgb);
        let (other, _) = microprofiler_flamegraph(&root, "capture.json", Some(1)).unwrap();
        assert_eq!(other["covered_ms"], 2.);
        assert_eq!(other["top_scopes"][0]["self_ms"], 2.);
        assert!(microprofiler_flamegraph(&root, "capture.json", Some(2)).is_err());
        assert!(microprofiler_flamegraph(&root, "capture.json", Some(3)).is_err());
    }

    #[test]
    fn stitched_frames_omit_the_unobserved_scope_interval() {
        let mut data =
            crate::profile::frame_mcp::normalize_viewer(serde_json::from_str(FIXTURE).unwrap())
                .unwrap();
        data["Frames"][0]["frame_id"] = json!(1);
        data["Frames"][1]["frame_id"] = json!(2);
        data["Frames"][0]["absolute_frame_id"] = json!(500);
        data["Frames"][1]["absolute_frame_id"] = json!(501);
        assert_eq!(decode(&data).unwrap()[0].covered_ms, 14.);
        data["Frames"][1]["absolute_frame_id"] = json!(503);
        let lane = &decode(&data).unwrap()[0];
        assert_eq!(lane.covered_ms, 7.);
        assert_eq!(lane.promoted_roots, 3);
        assert_eq!(lane.incomplete_entries, 2);
        assert_eq!(lane.unmatched_exits, 2);
        data["Frames"][1]["absolute_frame_id"] = json!(501);
        data["Frames"][1]["frame_id"] = json!(3);
        assert_eq!(decode(&data).unwrap()[0].covered_ms, 7.);
    }

    #[test]
    fn gaps_and_partial_frames_cannot_manufacture_scope_time() {
        let mut data =
            crate::profile::frame_mcp::normalize_viewer(serde_json::from_str(FIXTURE).unwrap())
                .unwrap();
        data["Frames"][1]["framestart"] = json!(10.5);
        let lane = &decode(&data).unwrap()[0];
        assert_eq!(lane.covered_ms, 7.);
        assert_eq!(lane.incomplete_entries, 2);
        assert_eq!(lane.unmatched_exits, 2);
        data["Frames"][1]["cpu_partial"] = json!(true);
        let lane = &decode(&data).unwrap()[0];
        assert_eq!(lane.covered_ms, 3.);
        assert_eq!(lane.incomplete_entries, 1);
        assert_eq!(lane.unmatched_exits, 0);
    }
}
