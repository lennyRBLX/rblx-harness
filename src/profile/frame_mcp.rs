mod memory_comparison;
use memory_comparison::Readings;

use super::{analyze, truthy, Coverage, LIMIT};
use anyhow::{bail, ensure, Context, Result};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    env, fs,
    io::{Read, Seek},
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FrameArgs {
    /// Project-relative MicroProfiler viewer-data JSON, R0FL HTML, or LibMP .x.html/.gprx capture.
    pub path: String,
    /// Exact timed scope or prefix followed by a slash. Omit to inspect all recorded frames.
    pub marker: Option<String>,
    /// Optional expected Roblox PlaceId.
    pub place: Option<String>,
    /// Require a complete numbered marker sequence /1 through /N, one index per frame.
    #[schemars(range(min = 1, max = 100000))]
    pub expected_frames: Option<usize>,
    /// Minimum captured frames in the selected interval; default 1.
    #[schemars(range(min = 1, max = 100000))]
    pub minimum_frames: Option<usize>,
    /// Frame interval threshold in milliseconds, default 20.
    pub spike_ms: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MemoryArgs {
    /// Project-relative studio_stats/viewer JSON, R0FL HTML, LibMP .x.html/.gprx, or Counters CSV.
    pub path: String,
    /// Optional project-relative baseline of the same source and unit. Compare last observed values.
    pub baseline_path: Option<String>,
    /// Maximum tags or counters. Comparisons rank signed growth. Defaults to 32.
    #[schemars(range(min = 1, max = 128))]
    pub limit: Option<usize>,
}

const MAX_FRAMES: usize = 100000;
const MAX_MARKERS: usize = 64;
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

pub(super) fn load(root: &Path, name: &str, mode: &str) -> Result<Value> {
    let (path, mut file) = crate::open_project_file(root, name, LIMIT)?;
    match path
        .extension()
        .and_then(|v| v.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("json") => read_json(file),
        Some(ext @ ("html" | "htm" | "gprx")) => {
            let mut prefix = Vec::new();
            file.by_ref().take(16).read_to_end(&mut prefix)?;
            file.rewind()?;
            let libmp = ext == "gprx" || prefix.starts_with(b"<!--A0BF");
            let temp = tempfile::tempdir()?;
            let adapter = temp.path().join("decode.cjs");
            let script = if libmp {
                fs::write(
                    temp.path().join("LibMP.cjs"),
                    crate::toolchain::pinned_libmp_js()?,
                )?;
                include_str!("../../tools/frame_census/decode_libmp.cjs")
            } else {
                include_str!("../../tools/frame_census/decode_mcp.cjs")
            };
            fs::write(&adapter, script)?;
            let node_name = if cfg!(windows) { "node.exe" } else { "node" };
            let node = env::var_os("PATH").as_deref().and_then(|path| {
                env::split_paths(path).filter(|dir| dir.is_absolute())
                    .filter_map(|dir| dir.join(node_name).canonicalize().ok())
                    .find(|exe| !exe.starts_with(root) && exe.is_file())
            }).context("Node.js is required for MicroProfiler HTML/GPRX decoding; supply viewer-data JSON or install Node.js on PATH")?;
            let mut output = tempfile::tempfile()?;
            let mut errors = tempfile::tempfile()?;
            let mut command = Command::new(node);
            command.env_clear();
            #[cfg(windows)]
            if let Some(windows) = env::var_os("SystemRoot") {
                command.env("SystemRoot", windows);
            }
            let mut child = command
                .args(["--max-old-space-size=512", "--wasm-max-mem-pages=8192"])
                .arg(&adapter)
                .arg(mode)
                .current_dir(temp.path())
                .stdin(file)
                .stdout(output.try_clone()?)
                .stderr(errors.try_clone()?)
                .spawn()
                .context("could not start MicroProfiler decoder")?;
            let start = Instant::now();
            let status = loop {
                if let Some(status) = child.try_wait()? {
                    break status;
                }
                if start.elapsed() >= Duration::from_secs(45) {
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!("MicroProfiler decoding timed out");
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            if !status.success() {
                errors.rewind()?;
                let mut message = String::new();
                errors.take(512).read_to_string(&mut message)?;
                bail!(
                    "MicroProfiler decoding failed: {}",
                    message.lines().next().unwrap_or("decoder exited")
                );
            }
            output.rewind()?;
            read_json(output)
        }
        _ => bail!("expected a project-relative .json, .html or .gprx profile"),
    }
}

fn place(data: &Value) -> Option<String> {
    match &data["GeneralInfo"]["PlaceId"] {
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
        "expected 1..100000 captured frames"
    );
    if let Some(status) = data.get("ThreadClobbered") {
        let flags = status.as_array().context("invalid ThreadClobbered table")?;
        ensure!(!flags.iter().any(truthy), "clobbered MicroProfiler capture");
    }
    Ok(frames)
}

pub(super) fn interval(frame: &Value, index: usize) -> Result<(f64, f64)> {
    ensure!(
        !truthy(&frame["incomplete"]) && !truthy(&frame["paused"]),
        "incomplete or paused frame {index}"
    );
    let start = super::num(&frame["framestart"])?;
    let end = super::num(&frame["frameend"])?;
    ensure!(
        end > start && (end - start).is_finite(),
        "invalid interval for frame {index}"
    );
    Ok((start, end))
}

#[derive(Default)]
struct Marker {
    starts: usize,
    completed: usize,
    inclusive_ms: f64,
    max_ms: f64,
}

fn observe(
    frame: &Value,
    timers: &HashMap<u64, &str>,
    markers: &mut BTreeMap<String, Marker>,
) -> Result<()> {
    let [kinds, ids, times] = ["tt", "ti", "ts"].map(|k| frame.get(k).and_then(Value::as_array));
    match (kinds, ids, times) {
        (None, None, None) if ["tt", "ti", "ts"].iter().all(|k| frame.get(k).is_none()) => {
            return Ok(())
        }
        (Some(kinds), Some(ids), Some(times))
            if kinds.len() == ids.len() && kinds.len() == times.len() =>
        {
            for ((kinds, ids), times) in kinds.iter().zip(ids).zip(times) {
                let (kinds, ids, times) = (
                    kinds.as_array().context("invalid event kinds")?,
                    ids.as_array().context("invalid event IDs")?,
                    times.as_array().context("invalid event times")?,
                );
                ensure!(
                    kinds.len() == ids.len() && kinds.len() == times.len(),
                    "incomplete frame event arrays"
                );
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
                    } else if let Some((begin_id, begin)) = stack.pop() {
                        if begin_id != id {
                            // A frame boundary can split the profiler's per-thread event stack.
                            stack.clear();
                        } else {
                            ensure!(time >= begin, "invalid timer interval");
                            let scope = markers.get_mut(*name).context("missing timer entry")?;
                            scope.completed += 1;
                            scope.inclusive_ms += time - begin;
                            scope.max_ms = scope.max_ms.max(time - begin);
                        }
                    }
                }
            }
        }
        _ => bail!("incomplete frame event tables"),
    }
    Ok(())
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
        "expected_frames requires a numbered marker and a count in 1..100000"
    );
    let data = load(root, &args.path, "frames")?;
    let place_id = place(&data);
    ensure!(
        args.place.is_none() || args.place == place_id,
        "wrong or unavailable PlaceId"
    );
    let frames = captured(&data)?;
    let timer_list = data["TimerInfo"]
        .as_array()
        .context("missing MicroProfiler TimerInfo array")?;
    let mut timers = HashMap::new();
    for timer in timer_list {
        let id = timer["id"].as_u64().context("invalid timer ID")?;
        let name = timer["name"]
            .as_str()
            .filter(|s| s.len() <= 8192)
            .context("invalid timer name")?;
        ensure!(timers.insert(id, name).is_none(), "duplicate timer ID");
    }
    let mut markers = BTreeMap::new();
    let mut periods = Vec::new();
    let mut spikes = Vec::new();
    let mut previous_start = None;
    let mut spike_count = 0;
    for (index, frame) in frames.iter().enumerate() {
        let (start, end) = interval(frame, index)?;
        ensure!(
            previous_start.is_none_or(|last| start >= last),
            "frames are out of order"
        );
        previous_start = Some(start);
        let period = end - start;
        periods.push(period);
        if period > spike {
            spike_count += 1;
            if spikes.len() < 128 {
                let mut entry = json!({"index":index,"interval_ms":period});
                for key in ["frame_id", "absolute_frame_id"] {
                    if let Some(id) = frame.get(key) {
                        entry[key] = json!(id.as_u64().context("invalid native frame ID")?);
                    }
                }
                spikes.push(entry);
            }
        }
        observe(frame, &timers, &mut markers)?;
    }
    ensure!(periods.len() >= minimum, "insufficient observed frames");
    let mut sorted: Vec<_> = markers.into_iter().collect();
    sorted.sort_by(|(na, a), (nb, b)| {
        b.inclusive_ms
            .total_cmp(&a.inclusive_ms)
            .then_with(|| na.cmp(nb))
    });
    let marker_count = sorted.len();
    let markers: Vec<_> = sorted.into_iter().take(MAX_MARKERS).map(|(name,m)| json!({
        "name": name, "entered": m.starts, "completed":m.completed, "inclusive_total_ms":m.inclusive_ms, "max_completed_ms":m.max_ms
    })).collect();
    periods.sort_by(f64::total_cmp);
    let percentile = |p: usize| periods[(periods.len() * p).div_ceil(100) - 1];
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
    Ok(json!({
        "path":args.path, "source":"microprofiler","place_id":place_id,"coverage":"sample","frame_count":periods.len(),
        "frame_interval_ms":{"mean":periods.iter().sum::<f64>()/periods.len() as f64,"p50":percentile(50),"p95":percentile(95),"max":periods.last()},
        "spike_threshold_ms":spike,"spike_count":spike_count,"spikes":spikes,
        "marker_metric":"Inclusive durations of matching enter/leave events within one thread and frame",
        "marker_count":marker_count,"markers":markers,"window":window,
    }))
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

fn frame_memory(data: &Value, limit: usize, readings: Option<&mut Readings>) -> Result<Value> {
    let frames = captured(data)?;
    let len = frames.len();
    let modern = data["LibMP"] == true;
    let mut used = Series::default();
    let mut free = Series::default();
    let mut first_start = 0.;
    let mut last_end = 0.;
    for (i, frame) in frames.iter().enumerate() {
        let (start, end) = interval(frame, i)?;
        if i == 0 {
            first_start = start;
        }
        ensure!(end >= last_end || i == 0, "frames are out of order");
        last_end = end;
        let keys = if modern {
            ["used_memory_bytes", "free_memory_bytes"]
        } else {
            ["usedmemorymb", "freememorymb"]
        };
        for (key, series) in keys.into_iter().zip([&mut used, &mut free]) {
            if let Some(raw) = frame.get(key).filter(|v| !v.is_null()) {
                series.observe(i, len, raw)?;
            }
        }
    }
    let mut readings = readings;
    if let Some(capture) = readings.as_deref_mut() {
        capture.metrics.insert(
            if modern { "used_bytes" } else { "used_mb" },
            used.last_observed.clone(),
        );
        capture.metrics.insert(
            if modern { "free_bytes" } else { "free_mb" },
            free.last_observed.clone(),
        );
    }
    if modern {
        let counters = data["LibMPCounters"]
            .as_array()
            .context("missing LibMP memory counters")?;
        ensure!(
            used.samples > 0 || !counters.is_empty(),
            "no recorded LibMP memory samples"
        );
        ensure!(counters.len() <= 100000, "too many LibMP memory counters");
        let mut values = Vec::with_capacity(counters.len());
        let mut observation_frames = std::collections::BTreeSet::new();
        for counter in counters {
            let name = counter["name"]
                .as_str()
                .filter(|s| s.starts_with("/memory/") && s.len() <= 2048)
                .context("invalid LibMP memory counter name")?;
            let bytes = counter["value_bytes"]
                .as_u64()
                .context("invalid LibMP memory counter bytes")?;
            let frame = counter["frame_id"]
                .as_u64()
                .context("invalid counter frame ID")?;
            values.push((name, bytes, frame));
            observation_frames.insert(frame);
        }
        if let Some(capture) = readings {
            // Use the latest sample of each full counter path, irrespective of input order.
            values.sort_unstable_by_key(|&(name, _, frame)| (name, frame));
            for rows in values.windows(2) {
                let [(name, bytes, frame), (other, value, at)] = rows else {
                    unreachable!()
                };
                ensure!(
                    name != other || frame != at || bytes == value,
                    "conflicting LibMP counter samples"
                );
            }
            for &(name, bytes, _) in &values {
                capture.categories.insert(name.to_owned(), bytes.into());
            }
        }
        values.sort_by(|(na, a, _), (nb, b, _)| b.cmp(a).then_with(|| na.cmp(nb)));
        let count = values.len();
        let selected: Vec<_> = values
            .into_iter()
            .take(limit)
            .map(|(name, bytes, frame)| json!({"name":name,"value_bytes":bytes,"frame_id":frame}))
            .collect();
        let (coverage, sample_count) = if used.samples == 0 {
            ("counter_samples", observation_frames.len())
        } else {
            ("sample", used.samples)
        };
        return Ok(
            json!({"source":"libmp","coverage":coverage,"unit":"bytes","place_id":place(data),
            "frame_count":len,"sample_count":sample_count,"elapsed_s":(last_end-first_start)/1000.,
            "used_bytes":used.json(),"free_bytes":free.json(),"counter_count":count,
            "counter_coverage":"last recorded sample per counter","counters":selected}),
        );
    }
    ensure!(used.samples > 0 && used.peak > 0., "capture has no recorded MicroProfiler usedmemorymb values; capture studio_stats or provide a frame dump with memory telemetry");
    Ok(
        json!({"source":"microprofiler","coverage":"sample","unit":"MB","place_id":place(data),
        "sample_count":len,"elapsed_s":(last_end-first_start)/1000.,"used_mb":used.json(),"free_mb":free.json()}),
    )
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
    ensure!(
        !counters.is_empty(),
        "no /memory/ byte counters in this export"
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
        let data = load(root, path, "memory")?;
        if data["schema"] == "roblox-stats-memory-v1" {
            stats_memory(&data, limit, readings)?
        } else if data.get("Frames").is_some() {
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
        let fixture = include_str!("../../tests/fixtures/profiler-window.json");
        fs::write(root.join("dump.json"), fixture).unwrap();
        let mut query = args("dump.json");
        let result = frames(&root, &query).unwrap();
        assert_eq!(result["frame_count"], 3);
        assert_eq!(result["coverage"], "sample");
        assert_eq!(result["markers"][0]["name"], "Spatial/B08/box");
        assert_eq!(result["markers"][0]["completed"], 3);
        assert!(result["frame_interval_ms"]["p95"].as_f64().unwrap() > 17.);
        query.marker = Some("Spatial/B08/box".into());
        assert_eq!(
            frames(&root, &query).unwrap()["window"]["coverage"],
            "sample"
        );
        query.expected_frames = Some(3);
        assert!(frames(&root, &query).is_err());
        let mut dump: Value = serde_json::from_str(fixture).unwrap();
        dump["TimerInfo"] = json!([{"id": 1,"name":"Spatial/B08/box/1"},{"id": 2,"name":"Spatial/B08/box/2"},{"id": 3,"name":"Spatial/B08/box/3"}]);
        for (index, frame) in dump["Frames"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            frame["ti"] = json!([[index + 1, index + 1, 0]]);
        }
        fs::write(root.join("dump.json"), dump.to_string()).unwrap();
        assert_eq!(frames(&root, &query).unwrap()["window"]["coverage"], "full");
        for (i, frame) in dump["Frames"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            frame["absolute_frame_id"] = json!(900 + i);
            frame["frame_id"] = json!(1 + i);
        }
        query.spike_ms = Some(16.);
        fs::write(root.join("dump.json"), dump.to_string()).unwrap();
        let observed = frames(&root, &query).unwrap();
        assert_eq!(observed["spikes"][0]["absolute_frame_id"], 900);
        assert_eq!(observed["spikes"][0]["frame_id"], 1);
        dump["Frames"][2]["absolute_frame_id"] = json!(904);
        fs::write(root.join("dump.json"), dump.to_string()).unwrap();
        assert!(frames(&root, &query).is_err());
        dump["Frames"][2]["absolute_frame_id"] = json!(902);
        dump["Frames"][0]["ti"] = json!([[2, 2, 0]]);
        dump["Frames"][1]["ti"] = json!([[1, 1, 0]]);
        fs::write(root.join("dump.json"), dump.to_string()).unwrap();
        assert!(frames(&root, &query).is_err());
        dump["Frames"][0]["tt"] = json!([[1]]);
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
        let dump = json!({"Frames":[{"framestart":0,"frameend":16,"usedmemorymb":3792.0,"freememorymb":2184.1},
            {"framestart":16,"frameend":32,"usedmemorymb":3795.0,"freememorymb":2180.}]});
        let memory = frame_memory(&dump, 32, None).unwrap();
        assert_eq!(memory["used_mb"]["delta"], 3.);
        assert_eq!(memory["free_mb"]["first"], 2184.1);
        let modern = json!({"LibMP":true,"Frames":[{"frame_id":1,"framestart":0,"frameend":16,"used_memory_bytes":2048,"free_memory_bytes":4096},{"frame_id":2,"framestart":16,"frameend":32,"used_memory_bytes":2560,"free_memory_bytes":3584}],
            "LibMPCounters":[{"name":"/memory/Luau/heap","frame_id":2,"value_bytes":1024}]});
        let memory = frame_memory(&modern, 1, None).unwrap();
        assert_eq!(memory["unit"], "bytes");
        assert_eq!(memory["used_bytes"]["delta"], 512.);
        assert_eq!(memory["sample_count"], 2);
        assert_eq!(memory["counters"][0]["frame_id"], 2);
        let empty = json!({"Frames":[{"framestart":0,"frameend":16}]});
        assert!(frame_memory(&empty, 32, None).is_err());
    }
}
