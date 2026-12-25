mod fast_clusters;
mod memory_comparison;
pub(crate) mod physics;
pub(crate) mod scopes;
pub(crate) mod summary;
use memory_comparison::Readings;

use super::{analyze, Coverage, LIMIT};
use anyhow::{bail, ensure, Context, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::Read,
    path::Path,
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrameArgs {
    /// Project-relative viewer-data JSON, such as microprofiler_snapshot's viewer_data_path.
    pub path: String,
    /// Exact timed scope, or a prefix ending in `/`, that bounds the workload window. Omit to
    /// read every frame.
    pub marker: Option<String>,
    /// Roblox PlaceId the capture must come from, as decimal digits.
    pub place: Option<String>,
    /// Require markers /1 through /N, one per frame; 1 to 256.
    #[schemars(range(min = 1, max = 256))]
    pub expected_frames: Option<usize>,
    /// Fewest captured frames the window may hold, 1 to 256. Default 1.
    #[schemars(range(min = 1, max = 256))]
    pub minimum_frames: Option<usize>,
    /// Frame interval in milliseconds above which a frame is a spike. Default 20.
    pub spike_ms: Option<f64>,
    /// Timed CPU scopes to summarize per frame, exact or a prefix ending in `/`, 1 to 32. With a
    /// marker, only the frames of its window count.
    #[schemars(length(min = 1, max = 32))]
    pub scopes: Option<Vec<String>>,
    /// Add one row per captured frame. Default false.
    pub frame_rows: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MemoryArgs {
    /// Project-relative studio_stats JSON, MicroProfiler viewer-data JSON or archived Counters CSV.
    pub path: String,
    /// Project-relative baseline of the same source and unit; compares the last values of each.
    pub baseline_path: Option<String>,
    /// Tags or counters to return, 1 to 128; comparisons rank by signed growth. Default 32.
    #[schemars(range(min = 1, max = 128))]
    pub limit: Option<usize>,
}

const MAX_FRAMES: usize = 256;
const VIEWER_FORMAT: &str = "RobloxMicroProfiler.InitData.v1";
const MAX_MARKERS: usize = 64;
const MAX_SCOPES: usize = 32;
/// Spikes listed, the longest ones in frame order; `spike_count` counts them all.
const MAX_SPIKES: usize = 32;
const MAX_SAMPLES: usize = 10000;

fn read_json(mut input: fs::File) -> Result<Value> {
    let mut bytes = Vec::new();
    input.by_ref().take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= LIMIT,
        "profile artifact exceeds size limit"
    );
    serde_json::from_slice(&bytes).context("invalid profile JSON")
}

fn load_json(root: &Path, name: &str) -> Result<Value> {
    let (path, file) = crate::open_project_file(root, name, LIMIT)?;
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json")),
        "expected a project-relative profile JSON file"
    );
    read_json(file)
}

pub(super) fn load_viewer(root: &Path, name: &str) -> Result<Value> {
    normalize_viewer(load_json(root, name)?)
}

pub(super) fn normalize_viewer(mut data: Value) -> Result<Value> {
    ensure!(
        data["Format"] == VIEWER_FORMAT,
        "expected package viewer-data JSON"
    );
    let timers = data["Timers"]
        .as_array()
        .context("missing viewer timer table")?;
    data["TimerInfo"] = json!(timers
        .iter()
        .map(|timer| json!({"id":timer["Id"], "name":timer["Name"]}))
        .collect::<Vec<_>>());
    let threads = data["Threads"]
        .as_array()
        .context("missing viewer thread table")?;
    ensure!(
        threads
            .iter()
            .all(|thread| thread["Name"].is_string() && thread["IsGpu"].is_boolean()),
        "invalid viewer thread descriptor"
    );
    let thread_count = threads.len();
    let names = json!(threads
        .iter()
        .map(|thread| &thread["Name"])
        .collect::<Vec<_>>());
    let gpu = json!(threads
        .iter()
        .map(|thread| &thread["IsGpu"])
        .collect::<Vec<_>>());
    data["ThreadNames"] = names;
    data["ThreadGpu"] = gpu;
    data["GeneralInfo"] = json!({"PlaceId": data["PlaceId"]});
    let metadata = data["Harness"]["Frames"].clone();
    let frames = data["Frames"]
        .as_array_mut()
        .context("missing viewer frame table")?;
    ensure!(
        (1..=MAX_FRAMES).contains(&frames.len()),
        "expected 1..256 captured frames"
    );
    ensure!(
        metadata.is_null()
            || metadata
                .as_array()
                .is_some_and(|rows| rows.len() == frames.len()),
        "inconsistent viewer frame metadata"
    );
    for (index, frame) in frames.iter_mut().enumerate() {
        let meta = &metadata[index];
        let fields = frame.as_object_mut().context("invalid viewer frame")?;
        for (source, target) in [
            ("Id", "frame_id"),
            ("FrameStart", "framestart"),
            ("FrameEnd", "frameend"),
            ("Types", "tt"),
            ("TimerIds", "ti"),
            ("Times", "ts"),
            ("Paused", "paused"),
        ] {
            let value = fields
                .remove(source)
                .with_context(|| format!("missing viewer frame {source}"))?;
            fields.insert(target.into(), value);
        }
        ensure!(
            frame["frame_id"].is_u64()
                && frame["paused"].is_boolean()
                && frame["Incomplete"].is_boolean()
                && frame["GpuIncomplete"].is_boolean()
                && ["tt", "ti", "ts"].iter().all(|key| {
                    frame[*key]
                        .as_array()
                        .is_some_and(|rows| rows.len() == thread_count)
                }),
            "invalid viewer frame fields"
        );
        if !metadata.is_null() {
            ensure!(
                meta["AbsoluteFrameId"].is_u64()
                    && meta["CpuPartial"].is_boolean()
                    && meta["GpuPartial"].is_boolean(),
                "invalid viewer frame coverage metadata"
            );
            frame["absolute_frame_id"] = meta["AbsoluteFrameId"].clone();
        }
        frame["incomplete"] = json!(meta["Incomplete"]
            .as_bool()
            .unwrap_or_else(|| { frame["Incomplete"] == true && frame["GpuIncomplete"] == false }));
        frame["cpu_partial"] = meta["CpuPartial"].clone();
        frame["gpu_partial"] = json!(frame["GpuIncomplete"] == true || meta["GpuPartial"] == true);
        frame["cpu_unmatched_scopes"] = meta["CpuUnmatchedScopes"].clone();
        frame["cpu_open_scopes"] = meta["CpuOpenScopes"].clone();
    }
    Ok(data)
}

fn place(data: &Value) -> Option<String> {
    match &data["PlaceId"] {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        v => v.as_u64().map(|n| n.to_string()),
    }
}

pub(super) fn captured(data: &Value) -> Result<&Vec<Value>> {
    let frames = data["Frames"]
        .as_array()
        .context("missing MicroProfiler viewer Frames array")?;
    ensure!(
        (1..=MAX_FRAMES).contains(&frames.len()),
        "expected 1..256 captured frames"
    );
    Ok(frames)
}

pub(super) fn interval(frame: &Value, index: usize) -> Result<(f64, f64)> {
    let start = super::num(&frame["framestart"])?;
    let end = super::num(&frame["frameend"])?;
    ensure!(
        end >= start && (end - start).is_finite(),
        "invalid interval for frame {index}"
    );
    Ok((start, end))
}

/// Indices of a marker window's first and last frame, or none to read every frame.
type Window = Option<(usize, usize)>;

/// Whether a frame ran and has every CPU event.
fn is_measured(frame: &Value) -> bool {
    ["incomplete", "paused", "cpu_partial"]
        .iter()
        .all(|flag| frame[*flag] != true)
}

#[derive(Default)]
struct Marker {
    starts: usize,
    completed: usize,
    inclusive_ms: f64,
    max_ms: f64,
}

impl Marker {
    fn add(&mut self, other: &Marker) {
        self.starts += other.starts;
        self.completed += other.completed;
        self.inclusive_ms += other.inclusive_ms;
        self.max_ms = self.max_ms.max(other.max_ms);
    }
}

#[derive(Default)]
struct Edges {
    unmatched: usize,
    open: usize,
}

fn timer_names(data: &Value) -> Result<HashMap<u64, &str>> {
    let mut timers = HashMap::new();
    for timer in data["TimerInfo"]
        .as_array()
        .context("missing MicroProfiler TimerInfo array")?
    {
        let id = timer["id"].as_u64().context("invalid timer ID")?;
        let name = timer["name"]
            .as_str()
            .filter(|s| s.len() <= 8192)
            .context("invalid timer name")?;
        ensure!(timers.insert(id, name).is_none(), "duplicate timer ID");
    }
    Ok(timers)
}

/// One thread's event kinds, timer IDs and times in a frame.
fn thread_events(frame: &Value, thread: usize) -> Result<[&[Value]; 3]> {
    let rows = |key: &str, error: &'static str| {
        frame[key][thread]
            .as_array()
            .map(Vec::as_slice)
            .context(error)
    };
    let events = [
        rows("tt", "invalid event kinds")?,
        rows("ti", "invalid event IDs")?,
        rows("ts", "invalid event times")?,
    ];
    ensure!(
        events[1..].iter().all(|row| row.len() == events[0].len()),
        "incomplete frame event arrays"
    );
    Ok(events)
}

fn observe(
    frame: &Value,
    gpu_flags: &[Value],
    timers: &HashMap<u64, &str>,
    cpu_markers: &mut BTreeMap<String, Marker>,
    gpu_markers: &mut BTreeMap<String, Marker>,
) -> Result<Edges> {
    let mut edges = Edges::default();
    for (i, gpu) in gpu_flags.iter().enumerate() {
        let gpu = gpu == true;
        let [kinds, ids, times] = thread_events(frame, i)?;
        let partial = frame[if gpu { "gpu_partial" } else { "cpu_partial" }] == true;
        if frame["incomplete"] == true || frame["paused"] == true || partial {
            continue;
        }
        let markers = if gpu {
            &mut *gpu_markers
        } else {
            &mut *cpu_markers
        };
        let mut stack = Vec::new();
        for ((kind, id), time) in kinds.iter().zip(ids).zip(times) {
            let kind = kind.as_u64().context("invalid event kind")?;
            if kind > 1 {
                continue;
            }
            let id = id.as_u64().context("invalid timer ID")?;
            let time = super::num(time)?;
            let name = timers
                .get(&id)
                .context("frame event references unknown timer")?;
            if kind == 1 {
                markers.entry((*name).to_owned()).or_default().starts += 1;
                stack.push((id, time));
            } else if let Some(&(_, begin)) = stack.last().filter(|(begin_id, _)| *begin_id == id) {
                stack.pop();
                ensure!(time >= begin, "invalid timer interval");
                let scope = markers.get_mut(*name).context("missing timer entry")?;
                scope.completed += 1;
                scope.inclusive_ms += time - begin;
                scope.max_ms = scope.max_ms.max(time - begin);
            } else {
                if !gpu {
                    edges.unmatched += 1;
                    edges.open += stack.len();
                }
                stack.clear();
            }
        }
        if !gpu {
            edges.open += stack.len();
        }
    }
    Ok(edges)
}

fn rank_markers(markers: BTreeMap<String, Marker>) -> (usize, Vec<Value>) {
    let mut sorted: Vec<_> = markers.into_iter().collect();
    sorted.sort_by(|(na, a), (nb, b)| {
        b.inclusive_ms
            .total_cmp(&a.inclusive_ms)
            .then_with(|| na.cmp(nb))
    });
    let count = sorted.len();
    let rows = sorted.into_iter().take(MAX_MARKERS).map(|(name,m)| json!({
        "name": name, "entered": m.starts, "completed":m.completed, "inclusive_total_ms":m.inclusive_ms, "max_completed_ms":m.max_ms
    })).collect();
    (count, rows)
}

/// What the scopes that `wanted` names took in one frame, or none when none of them completed.
fn scope_total(wanted: &str, seen: &BTreeMap<String, Marker>) -> Option<Marker> {
    let mut total = Marker::default();
    for (name, marker) in seen {
        if name == wanted || (wanted.ends_with('/') && name.starts_with(wanted)) {
            total.add(marker);
        }
    }
    (total.completed > 0).then_some(total)
}

/// One scope's cost per frame over the frames of `window` that completed it.
fn scope_row(name: &str, totals: &[(usize, Marker)], frames: &[Value], window: Window) -> Value {
    let inside: Vec<_> = totals
        .iter()
        .filter(|(index, _)| window.is_none_or(|(first, last)| (first..=last).contains(index)))
        .collect();
    let worst = inside.iter().max_by(|a, b| a.1.inclusive_ms.total_cmp(&b.1.inclusive_ms));
    json!({
        "name": name, "frames": inside.len(),
        "calls": inside.iter().map(|(_, m)| m.completed).sum::<usize>(),
        "frame_ms": interval_times(inside.iter().map(|(_, m)| m.inclusive_ms).collect()),
        "max_call_ms": inside.iter().map(|(_, m)| m.max_ms).reduce(f64::max),
        "worst_frame": worst.map(|(index, _)| json!({
            "index": index, "frame_id": frames[*index]["frame_id"],
            "absolute_frame_id": frames[*index]["absolute_frame_id"],
        })),
    })
}

/// Mean, median, 95th percentile and maximum of per-frame milliseconds, or null.
fn interval_times(mut periods: Vec<f64>) -> Value {
    if periods.is_empty() {
        return Value::Null;
    }
    periods.sort_by(f64::total_cmp);
    let percentile = |p: usize| periods[(periods.len() * p).div_ceil(100) - 1];
    json!({
        "mean": periods.iter().sum::<f64>() / periods.len() as f64,
        "p50": percentile(50), "p95": percentile(95), "max": periods.last(),
    })
}

pub(crate) fn frames(root: &Path, args: &FrameArgs) -> Result<Value> {
    let minimum = args.minimum_frames.unwrap_or(1);
    let spike = args.spike_ms.unwrap_or(20.0);
    ensure!(
        (1..=MAX_FRAMES).contains(&minimum) && spike.is_finite() && spike > 0.,
        "invalid frame limits"
    );
    ensure!(
        args.marker
            .as_ref()
            .is_none_or(|m| !m.trim().is_empty() && m.len() <= 1024),
        "invalid marker name"
    );
    ensure!(
        args.expected_frames
            .is_none_or(|n| (1..=MAX_FRAMES).contains(&n) && args.marker.is_some()),
        "expected_frames requires a numbered marker and a count in 1..256"
    );
    let scopes = args.scopes.as_deref().unwrap_or_default();
    ensure!(
        args.scopes.is_none() || (1..=MAX_SCOPES).contains(&scopes.len()),
        "scopes must hold 1 to {MAX_SCOPES} names"
    );
    let data = load_viewer(root, &args.path)?;
    let place_id = place(&data);
    ensure!(
        args.place.is_none() || args.place == place_id,
        "wrong or unavailable PlaceId"
    );
    let frames = captured(&data)?;
    let timers = timer_names(&data)?;
    let mut cpu_markers = BTreeMap::new();
    let mut gpu_markers = BTreeMap::new();
    let gpu_flags = data["ThreadGpu"].as_array().unwrap();
    let mut periods = Vec::new();
    let mut spikes = Vec::new();
    let mut intervals = Vec::new();
    let mut totals: Vec<Vec<(usize, Marker)>> = scopes.iter().map(|_| Vec::new()).collect();
    let mut previous_start = None;
    for (index, frame) in frames.iter().enumerate() {
        let (start, end) = interval(frame, index)?;
        ensure!(
            previous_start.is_none_or(|last| start >= last),
            "frames are out of order"
        );
        previous_start = Some(start);
        let period = end - start;
        let timing_usable = frame["incomplete"] == false && frame["paused"] == false && period > 0.;
        let mut seen = BTreeMap::new();
        let edges = observe(frame, gpu_flags, &timers, &mut seen, &mut gpu_markers)?;
        for (scope, totals) in scopes.iter().zip(&mut totals) {
            totals.extend(scope_total(scope, &seen).map(|total| (index, total)));
        }
        for (name, marker) in seen {
            cpu_markers.entry(name).or_insert_with(Marker::default).add(&marker);
        }
        let entry = json!({
            "index":index, "interval_ms":period,
            "frame_id":frame["frame_id"], "absolute_frame_id":frame["absolute_frame_id"],
            "paused":frame["paused"], "incomplete":frame["incomplete"],
            "cpu_partial":frame["cpu_partial"], "gpu_partial":frame["gpu_partial"],
            "cpu_unmatched_scopes":frame["cpu_unmatched_scopes"].as_u64().or_else(|| {
                (frame["cpu_partial"] != true).then_some(edges.unmatched as u64)
            }),
            "cpu_open_scopes":frame["cpu_open_scopes"].as_u64().or_else(|| {
                (frame["cpu_partial"] != true).then_some(edges.open as u64)
            }),
        });
        if timing_usable {
            periods.push(period);
            if period > spike {
                spikes.push((period, entry.clone()));
            }
        }
        intervals.push(entry);
    }
    let spike_count = spikes.len();
    spikes.sort_by(|a, b| b.0.total_cmp(&a.0));
    spikes.truncate(MAX_SPIKES);
    spikes.sort_by_key(|(_, row)| row["index"].as_u64());
    let spikes: Vec<Value> = spikes.into_iter().map(|(_, row)| row).collect();
    ensure!(
        periods.len() >= minimum,
        "insufficient usable frame intervals"
    );
    let (marker_count, markers) = rank_markers(cpu_markers);
    let (gpu_marker_count, gpu_markers) = rank_markers(gpu_markers);
    let window = if let Some(marker) = &args.marker {
        let mode = if args.expected_frames.is_some() {
            Coverage::Full
        } else {
            Coverage::Sample
        };
        let mut reports = analyze(
            &data,
            place_id.as_deref().unwrap_or("None"),
            std::slice::from_ref(marker),
            mode,
            minimum as i64,
            args.expected_frames,
            spike,
            None,
        )?;
        let report = reports.pop().context("missing marker report")?;
        if args.expected_frames.is_some() {
            for key in ["absolute_frame_id", "frame_id"] {
                let window = &frames[report.first..=report.last];
                if window.iter().any(|frame| frame.get(key).is_some()) {
                    let first_id = window[0][key]
                        .as_u64()
                        .context("missing native frame ID in full window")?;
                    ensure!(
                        window.iter().enumerate().all(|(i, f)| f[key]
                            .as_u64()
                            .is_some_and(|id| first_id.checked_add(i as u64) == Some(id))),
                        "full workload window crosses a missing or stitched native frame"
                    );
                }
            }
        }
        Some(report)
    } else {
        None
    };
    let bounds = window.as_ref().map(|w| (w.first, w.last));
    let physics = physics::split(&data, bounds)?;
    let fast_clusters = fast_clusters::count(&data, bounds)?;
    let rows = scopes.iter().zip(&totals);
    let rows: Vec<Value> = rows.map(|(name, totals)| scope_row(name, totals, frames, bounds)).collect();
    let mut report = json!({
        "path":args.path, "source":"microprofiler","place_id":place_id,"side":data["Harness"]["Side"],"coverage":"sample","frame_count":frames.len(),
        "usable_timing_frames":periods.len(),
        "frame_interval_ms":interval_times(periods),
        "spike_threshold_ms":spike,"spike_count":spike_count,"spikes":spikes,
        "marker_metric":"Inclusive durations of matching enter/leave events within one thread and frame",
        "marker_count":marker_count,"markers":markers,"gpu_marker_count":gpu_marker_count,"gpu_markers":gpu_markers,"window":window,
        "physics":physics,"fast_clusters":fast_clusters,
    });
    if args.scopes.is_some() {
        report["scopes"] = json!(rows);
    }
    if args.frame_rows == Some(true) {
        report["frames"] = json!(intervals);
    }
    Ok(report)
}

/// The `physics` and `fast_clusters` blocks `frames` gives every frame of a viewer export that
/// has not been normalized. A block that cannot be computed names the reason, so a capture keeps
/// its other results.
pub(crate) fn blocks(viewer: Value) -> Value {
    let data = normalize_viewer(viewer).map_err(|error| format!("{error:#}"));
    let block = |compute: fn(&Value, Window) -> Result<Value>, mut failed: Value| {
        data.as_ref()
            .map_err(String::clone)
            .and_then(|data| compute(data, None).map_err(|error| format!("{error:#}")))
            .unwrap_or_else(|reason| {
                failed["reason"] = json!(reason);
                failed
            })
    };
    json!({
        "physics": block(
            physics::split,
            json!({"status": "unavailable", "reason": null, "missing_scopes": []}),
        ),
        "fast_clusters": block(
            fast_clusters::count,
            json!({"status": "unavailable", "reason": null}),
        ),
    })
}

#[derive(Default)]
struct Series {
    samples: usize,
    first: Option<f64>,
    latest: Option<f64>,
    last_observed: Option<serde_json::Number>,
    peak: f64,
}

impl Series {
    fn observe(&mut self, index: usize, len: usize, raw: &Value) -> Result<()> {
        let value = super::num(raw)?;
        ensure!(
            value.is_finite() && value >= 0.0,
            "invalid negative or nonfinite metric"
        );
        if index == 0 {
            self.first = Some(value);
        }
        if index + 1 == len {
            self.latest = Some(value);
        }
        self.last_observed = raw.as_number().cloned();
        self.peak = self.peak.max(value);
        self.samples += 1;
        Ok(())
    }

    fn json(&self) -> Value {
        if self.samples == 0 {
            return Value::Null;
        }
        let delta = self
            .first
            .zip(self.latest)
            .filter(|_| self.samples > 1)
            .map(|(a, b)| b - a);
        json!({"samples":self.samples,"first":self.first,"latest":self.latest,"peak":self.peak,"delta":delta})
    }
}

fn stats_memory(data: &Value, limit: usize, readings: Option<&mut Readings>) -> Result<Value> {
    let samples = data["samples"]
        .as_array()
        .context("missing Stats memory samples")?;
    let len = samples.len();
    ensure!(
        (1..=MAX_SAMPLES).contains(&len),
        "expected 1..10000 Stats samples"
    );
    let side = data["side"]
        .as_str()
        .filter(|s| matches!(*s, "CLIENT" | "SERVER"))
        .context("invalid Stats capture side")?;
    let place_id = match &data["place_id"] {
        Value::String(s) if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) => s.clone(),
        v => v
            .as_u64()
            .context("invalid Stats capture place_id")?
            .to_string(),
    };
    let tracking = data
        .get("memory_tracking_enabled")
        .map(|v| v.as_bool().context("invalid memory tracking flag"))
        .transpose()?;
    let mut total = Series::default();
    let mut instances = Series::default();
    let mut tags = BTreeMap::<String, Series>::new();
    let mut previous_time = None;
    let mut first_time = 0.;
    for (i, sample) in samples.iter().enumerate() {
        let time = super::num(&sample["elapsed_s"])?;
        ensure!(
            time >= 0. && previous_time.is_none_or(|p| time > p),
            "elapsed_s must be nonnegative and strictly increasing"
        );
        if i == 0 {
            first_time = time;
        }
        previous_time = Some(time);
        total.observe(i, len, &sample["total_mb"])?;
        if let Some(value) = sample.get("instance_count").filter(|v| !v.is_null()) {
            value.as_u64().context("invalid instance_count")?;
            instances.observe(i, len, value)?;
        }
        let values = &sample["tags_mb"];
        if values.is_null() || values.as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        let values = values
            .as_object()
            .context("tags_mb must map DeveloperMemoryTag names to MB")?;
        ensure!(
            tracking != Some(false) || values.is_empty(),
            "tags supplied with memory tracking disabled"
        );
        for (name, value) in values {
            ensure!(
                !name.trim().is_empty() && name.len() <= 256,
                "invalid memory tag"
            );
            tags.entry(name.clone())
                .or_default()
                .observe(i, len, value)?;
        }
        ensure!(tags.len() <= 256, "too many distinct memory tags");
    }
    if let Some(capture) = readings {
        capture
            .metrics
            .insert("total_mb", total.last_observed.clone());
        capture
            .metrics
            .insert("instance_count", instances.last_observed.clone());
        for (name, series) in &tags {
            if let Some(value) = &series.last_observed {
                capture.categories.insert(name.clone(), value.clone());
            }
        }
    }
    let tag_count = tags.len();
    let tag_status = if tags.is_empty() {
        "unavailable"
    } else if tags.values().any(|s| s.samples != len) {
        "partial"
    } else {
        "available"
    };
    let mut tags: Vec<_> = tags.into_iter().collect();
    tags.sort_by(|(na, a), (nb, b)| b.peak.total_cmp(&a.peak).then_with(|| na.cmp(nb)));
    let tags: Vec<_> = tags
        .into_iter()
        .take(limit)
        .map(|(name, s)| {
            let mut tag = s.json();
            tag["name"] = json!(name);
            tag
        })
        .collect();
    Ok(
        json!({"source":"roblox_stats", "coverage":"sample","unit":"MB","side":side,"place_id":place_id,
        "sample_count":len,"elapsed_s":previous_time.unwrap()-first_time,"total_mb":total.json(),
        "instance_count":instances.json(),"memory_tracking_enabled":tracking,"tag_status":tag_status,
        "tag_count":tag_count,"tags":tags}),
    )
}

fn viewer_counter_path(counter: &Value, by_id: &HashMap<u64, &Value>) -> Result<String> {
    let mut parts = Vec::new();
    let mut current = counter;
    while parts.len() < 64 {
        let name = current["Name"]
            .as_str()
            .context("invalid viewer counter name")?;
        if name.starts_with('/') {
            parts.push(name.trim_start_matches('/'));
            break;
        }
        parts.push(name);
        let parent = current["Parent"]
            .as_i64()
            .context("invalid counter parent ID")?;
        if parent == -1 {
            break;
        }
        current = by_id
            .get(&(u64::try_from(parent)?))
            .copied()
            .context("missing counter parent")?;
    }
    ensure!(parts.len() < 64, "invalid counter ancestry");
    parts.reverse();
    let path = format!(
        "/{}",
        parts
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("/")
    );
    ensure!(path.len() <= 2048, "memory counter path exceeds limit");
    Ok(path)
}

fn viewer_memory_history(
    data: &Value,
    frame_count: usize,
) -> Result<BTreeMap<String, BTreeMap<usize, u64>>> {
    let counters = data["Counters"]
        .as_array()
        .context("missing viewer counter table")?;
    ensure!(counters.len() <= 65535, "too many viewer counters");
    let mut by_id = HashMap::new();
    for counter in counters {
        let id = counter["Id"]
            .as_u64()
            .context("invalid viewer counter ID")?;
        ensure!(
            by_id.insert(id, counter).is_none(),
            "duplicate viewer counter ID"
        );
    }
    let mut result = BTreeMap::new();
    for counter in counters {
        if counter["FirstChild"] != -1 {
            continue;
        }
        let name = viewer_counter_path(counter, &by_id)?;
        if !name.starts_with("/memory/") {
            continue;
        }
        let minimum = counter["MinimumValue"]
            .as_u64()
            .context("invalid counter minimum")?;
        let values = counter["HistoryData"]
            .as_array()
            .context("missing counter history")?;
        ensure!(
            values.len() == frame_count,
            "counter history does not match viewer frames"
        );
        let series = values
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let offset = value.as_u64().context("invalid counter history value")?;
                Ok((
                    index,
                    minimum
                        .checked_add(offset)
                        .context("counter value overflow")?,
                ))
            })
            .collect::<Result<_>>()?;
        ensure!(
            result.insert(name, series).is_none(),
            "duplicate memory counter path"
        );
    }
    Ok(result)
}

fn observed_memory_history(
    recorded: &[Value],
    frame_ids: &HashMap<u64, usize>,
) -> Result<BTreeMap<String, BTreeMap<usize, u64>>> {
    ensure!(recorded.len() <= 65535, "too many memory counters");
    let mut counters = BTreeMap::new();
    for counter in recorded {
        let name = counter["Name"]
            .as_str()
            .filter(|name| name.starts_with("/memory/") && name.len() > 8 && name.len() <= 2048)
            .context("invalid memory counter path")?;
        let samples = counter["Samples"]
            .as_array()
            .context("missing memory counter samples")?;
        ensure!(
            samples.len() <= frame_ids.len(),
            "too many samples for a memory counter"
        );
        let mut series = BTreeMap::new();
        for sample in samples {
            let id = sample["FrameId"]
                .as_u64()
                .context("invalid counter frame ID")?;
            let index = *frame_ids
                .get(&id)
                .context("counter refers to an absent frame")?;
            let bytes = sample["Value"]
                .as_u64()
                .context("invalid memory counter bytes")?;
            ensure!(
                series.insert(index, bytes).is_none(),
                "duplicate counter sample"
            );
        }
        if !series.is_empty() {
            ensure!(
                counters.insert(name.to_owned(), series).is_none(),
                "duplicate memory counter path"
            );
        }
    }
    Ok(counters)
}

fn frame_memory(data: &Value, limit: usize, readings: Option<&mut Readings>) -> Result<Value> {
    let frames = captured(data)?;
    let mut frame_ids = HashMap::new();
    for (index, frame) in frames.iter().enumerate() {
        let id = frame["Id"].as_u64().context("invalid viewer frame ID")?;
        ensure!(
            frame_ids.insert(id, index).is_none(),
            "duplicate viewer frame ID"
        );
    }
    let recorded = data["Harness"]["Memory"].as_array();
    let (coverage, counters) = if let Some(recorded) = recorded {
        (
            "observed_counter_samples",
            observed_memory_history(recorded, &frame_ids)?,
        )
    } else {
        (
            "viewer_history_estimate",
            viewer_memory_history(data, frames.len())?,
        )
    };
    ensure!(
        !counters.is_empty(),
        "capture contains no leaf memory counter samples"
    );
    if let Some(capture) = readings {
        capture.categories.extend(
            counters.iter().map(|(name, samples)| {
                (name.clone(), (*samples.last_key_value().unwrap().1).into())
            }),
        );
    }
    let mut rows: Vec<_> = counters.into_iter().collect();
    rows.sort_by(|(na, a), (nb, b)| {
        b.last_key_value()
            .unwrap()
            .1
            .cmp(a.last_key_value().unwrap().1)
            .then_with(|| na.cmp(nb))
    });
    let count = rows.len();
    let mut sampled_frames = std::collections::BTreeSet::new();
    for (_, samples) in &rows {
        sampled_frames.extend(samples.keys().copied());
    }
    let counters: Vec<_> = rows
        .into_iter()
        .take(limit)
        .map(|(name, samples)| {
            let (&first_index, first) = samples.first_key_value().unwrap();
            let (&last_index, last) = samples.last_key_value().unwrap();
            json!({
                "name":name,"samples":samples.len(),"value_bytes":last,
                "first_bytes":first,"peak_bytes":samples.values().max(),
                "first_frame_id":frames[first_index]["Id"],"frame_id":frames[last_index]["Id"],
                "first_absolute_frame_id":data["Harness"]["Frames"][first_index]["AbsoluteFrameId"],
                "absolute_frame_id":data["Harness"]["Frames"][last_index]["AbsoluteFrameId"]
            })
        })
        .collect();
    let start = super::num(&frames[0]["FrameStart"])?;
    let end = super::num(&frames[frames.len() - 1]["FrameEnd"])?;
    ensure!(
        end >= start && (end - start).is_finite(),
        "invalid memory capture window"
    );
    Ok(json!({
        "source":"microprofiler","coverage":coverage,"unit":"bytes","place_id":place(data),
        "side":data["Harness"]["Side"],"frame_count":frames.len(),"sample_count":sampled_frames.len(),
        "elapsed_s":(end-start)/1000.,"counter_count":count,"counters":counters
    }))
}

// ExportCountersCSV writes unquoted names, followed by two integer columns. Split
// from the right so commas in counter names survive the original viewer format.
fn counters_memory(
    root: &Path,
    name: &str,
    limit: usize,
    readings: Option<&mut Readings>,
) -> Result<Value> {
    const MAX_CSV_BYTES: u64 = 8 * 1024 * 1024;
    let (_, file) = crate::open_project_file(root, name, MAX_CSV_BYTES)?;
    let mut text = String::new();
    file.take(MAX_CSV_BYTES + 1).read_to_string(&mut text)?;
    ensure!(
        text.len() as u64 <= MAX_CSV_BYTES,
        "counter CSV exceeds size limit"
    );
    let mut rows = text.lines();
    let header = rows
        .next()
        .context("empty Counters CSV")?
        .trim_start_matches('\u{feff}');
    ensure!(
        header
            .split(',')
            .map(str::trim)
            .eq(["Name", "Value", "Limit"]),
        "expected native MicroProfiler CSV header Name, Value, Limit"
    );
    let mut counters = BTreeMap::new();
    for row in rows.filter(|s| !s.trim().is_empty()) {
        let mut fields = row.rsplitn(3, ',').map(str::trim);
        let cap = fields.next().context("missing counter limit")?;
        let value = fields.next().context("missing counter value")?;
        let path = fields.next().context("missing counter name")?;
        if !path.starts_with("/memory/") {
            continue;
        }
        ensure!(path.len() <= 2048 && path.len() > 8, "invalid counter path");
        let bytes = value
            .parse::<u64>()
            .context("invalid memory counter bytes")?;
        let cap = cap.parse::<u64>().context("invalid memory counter limit")?;
        ensure!(
            counters.insert(path, (bytes, cap)).is_none(),
            "duplicate memory counter path"
        );
        ensure!(counters.len() <= 100000, "too many memory counters");
    }
    let parents: Vec<_> = counters
        .keys()
        .copied()
        .filter(|path| {
            let prefix = format!("{path}/");
            counters
                .range(prefix.as_str()..)
                .next()
                .is_some_and(|(child, _)| child.starts_with(&prefix))
        })
        .collect();
    for parent in parents {
        counters.remove(parent);
    }
    ensure!(
        !counters.is_empty(),
        "no /memory/ leaf byte counters in this export"
    );
    if let Some(capture) = readings {
        capture.categories.extend(
            counters
                .iter()
                .map(|(&name, &(value, _))| (name.to_owned(), value.into())),
        );
    }
    let count = counters.len();
    let mut rows: Vec<_> = counters.into_iter().collect();
    rows.sort_by(|(na, (a, _)), (nb, (b, _))| b.cmp(a).then_with(|| na.cmp(nb)));
    let counters: Vec<_> = rows
        .into_iter()
        .take(limit)
        .map(|(path, (bytes, cap))| {
            json!({
                "name":path,"value_bytes":bytes,"limit_bytes":(cap>0).then_some(cap)
            })
        })
        .collect();
    Ok(
        json!({"source":"microprofiler_counters","coverage":"snapshot","unit":"bytes","sample_count":1,
        "counter_count":count,"counters":counters}),
    )
}

fn memory_report(
    root: &Path,
    path: &str,
    limit: usize,
    readings: Option<&mut Readings>,
) -> Result<Value> {
    let mut report = if Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
    {
        counters_memory(root, path, limit, readings)?
    } else {
        let data = load_json(root, path)?;
        if data["schema"] == "roblox-stats-memory-v1" {
            stats_memory(&data, limit, readings)?
        } else if data["Format"] == VIEWER_FORMAT {
            frame_memory(&data, limit, readings)?
        } else {
            bail!("expected roblox-stats-memory-v1 or MicroProfiler viewer-data JSON");
        }
    };
    report["path"] = json!(path);
    Ok(report)
}

pub(crate) fn memory(root: &Path, args: &MemoryArgs) -> Result<Value> {
    let limit = args.limit.unwrap_or(32);
    ensure!((1..=128).contains(&limit), "limit must be 1..128");
    let Some(baseline_path) = &args.baseline_path else {
        return memory_report(root, &args.path, limit, None);
    };
    let mut candidate = Readings::default();
    let mut baseline = Readings::default();
    let mut report = memory_report(root, &args.path, limit, Some(&mut candidate))?;
    let before = memory_report(root, baseline_path, 0, Some(&mut baseline))?;
    report["comparison"] =
        memory_comparison::compare(&before, &report, baseline, candidate, limit)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(path: &str) -> FrameArgs {
        serde_json::from_value(json!({"path":path})).unwrap()
    }

    #[test]
    fn sampled_intervals_and_complete_ordered_window() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path().canonicalize().unwrap();
        let fixture = include_str!("../../tests/fixtures/microprofiler-viewer-data.json");
        fs::write(root.join("dump.json"), fixture).unwrap();
        let mut query = args("dump.json");
        let result = frames(&root, &query).unwrap();
        assert_eq!(result["frame_count"], 3);
        assert_eq!(result["coverage"], "sample");
        assert_eq!(result["markers"][0]["name"], "Spatial/B08/box");
        assert_eq!(result["markers"][0]["completed"], 3);
        assert_eq!(result["gpu_markers"][0]["name"], "Draw");
        assert!(result["frame_interval_ms"]["p95"].as_f64().unwrap() > 17.);
        query.marker = Some("Spatial/B08/box".into());
        assert_eq!(
            frames(&root, &query).unwrap()["window"]["coverage"],
            "sample"
        );
        query.expected_frames = Some(3);
        assert!(frames(&root, &query).is_err());
        let mut dump: Value = serde_json::from_str(fixture).unwrap();
        dump["Timers"] = json!([
            {"Id":0,"Name":"Spatial/B08/box/1"},{"Id":1,"Name":"Draw"},
            {"Id":2,"Name":"Spatial/B08/box/2"},{"Id":3,"Name":"Spatial/B08/box/3"}
        ]);
        for (index, frame) in dump["Frames"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            let id = if index == 0 { 0 } else { index + 1 };
            frame["TimerIds"][0] = json!([id, id]);
        }
        fs::write(root.join("dump.json"), dump.to_string()).unwrap();
        assert_eq!(frames(&root, &query).unwrap()["window"]["coverage"], "full");
        query.spike_ms = Some(16.);
        fs::write(root.join("dump.json"), dump.to_string()).unwrap();
        let observed = frames(&root, &query).unwrap();
        assert_eq!(observed["spikes"][0]["absolute_frame_id"], 900);
        assert_eq!(observed["spikes"][0]["frame_id"], 1);
        dump["Harness"]["Frames"][2]["AbsoluteFrameId"] = json!(904);
        fs::write(root.join("dump.json"), dump.to_string()).unwrap();
        assert!(frames(&root, &query).is_err());
        dump["Harness"]["Frames"][2]["AbsoluteFrameId"] = json!(902);
        dump["Frames"][0]["TimerIds"][0] = json!([2, 2]);
        dump["Frames"][1]["TimerIds"][0] = json!([0, 0]);
        fs::write(root.join("dump.json"), dump.to_string()).unwrap();
        assert!(frames(&root, &query).is_err());
        dump["Frames"][0]["Types"][0] = json!([1]);
        fs::write(root.join("dump.json"), dump.to_string()).unwrap();
        assert!(frames(&root, &args("dump.json")).is_err());
    }

    #[test]
    fn native_counters_csv_reports_byte_values_and_excludes_rates() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::write(root.join("sample_counters.csv"),"Name, Value, Limit \n/instance_count, 102, 0\n/memory_aps/Luau/heap, 8, 0\n/memory/Luau/heap, 5028608, 0\n/memory/debug,tag, 16, 64\n").unwrap();
        let report = memory(
            &root,
            &MemoryArgs {
                path: "sample_counters.csv".into(),
                baseline_path: None,
                limit: Some(2),
            },
        )
        .unwrap();
        assert_eq!(report["unit"], "bytes");
        assert_eq!(report["coverage"], "snapshot");
        assert_eq!(report["counter_count"], 2);
        assert_eq!(report["counters"][0]["value_bytes"], 5028608);
        assert!(report["counters"][0]["limit_bytes"].is_null());
        assert_eq!(report["counters"][1]["name"], "/memory/debug,tag");
        assert_eq!(report["counters"][1]["limit_bytes"], 64);
    }

    #[test]
    fn memory_samples_preserve_missing_tags_and_endpoint_coverage() {
        let mut capture = json!({"side":"CLIENT","place_id":"123","memory_tracking_enabled":true,"samples":[
            {"elapsed_s":0.,"total_mb":85.,"instance_count":124,"tags_mb":{"LuaHeap":23.25,"GraphicsTexture":14.}},
            {"elapsed_s":1.5,"total_mb":90.,"instance_count":123,"tags_mb":{"LuaHeap":20.5}}]});
        let result = stats_memory(&capture, 2, None).unwrap();
        assert_eq!(result["total_mb"]["delta"], 5.);
        assert_eq!(result["tags"][0]["delta"], -2.75);
        assert_eq!(result["instance_count"]["delta"], -1.);
        assert_eq!(result["tag_status"], "partial");
        assert!(result["tags"][1]["latest"].is_null());
        assert!(result["tags"][1]["delta"].is_null());
        capture["memory_tracking_enabled"] = json!(false);
        assert!(stats_memory(&capture, 1, None).is_err());
        capture["samples"] = json!([{"elapsed_s":0,"total_mb":32.5,"tags_mb":[]}]);
        let single = stats_memory(&capture, 1, None).unwrap();
        assert_eq!(single["tag_status"], "unavailable");
        assert!(single["total_mb"]["delta"].is_null());
    }

    #[test]
    fn package_history_distinguishes_observed_and_filled_memory_samples() {
        let mut data: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/microprofiler-viewer-data.json"
        ))
        .unwrap();
        data["Harness"]["Memory"][0]["Samples"] = json!([
            {"FrameId":3,"Value":309},{"FrameId":1,"Value":300}
        ]);
        let observed = frame_memory(&data, 4, None).unwrap();
        assert_eq!(observed["coverage"], "observed_counter_samples");
        assert_eq!(observed["sample_count"], 2);
        assert_eq!(observed["counters"][0]["value_bytes"], 309);
        assert_eq!(observed["counters"][0]["absolute_frame_id"], 902);
        data.as_object_mut().unwrap().remove("Harness");
        let fallback = frame_memory(&data, 4, None).unwrap();
        assert_eq!(fallback["coverage"], "viewer_history_estimate");
        assert_eq!(fallback["counter_count"], 1);
        assert_eq!(fallback["counters"][0]["name"], "/memory/Luau/heap");
        assert_eq!(fallback["counters"][0]["peak_bytes"], 323);
        assert_eq!(fallback["sample_count"], 3);
    }
}
