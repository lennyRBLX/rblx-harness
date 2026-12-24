//! Shorten a MicroProfiler capture report to its coverage, worst readable frames and top counters.

use super::interval_times;
use crate::profile::num;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::cmp::Reverse;

/// Frames the capture analyzes: `WORST_COUNT` in `MicroProfilerCapture.luau`.
const WORST_FRAMES: usize = 5;
const MEMORY_COUNTERS: usize = 5;

fn scope(row: &Value) -> Value {
    let mut short = json!({
        "name": row["Name"], "inclusive_ms": row["InclusiveMilliseconds"],
        "calls": row["CallCount"],
    });
    if row["ScriptName"].is_string() {
        short["script"] = row["ScriptName"].clone();
    }
    short
}

/// A report frame with its coverage as percentages and its scopes as short rows.
fn frame(row: &Value) -> Result<Value> {
    let mut fields = row.as_object().context("invalid report frame")?.clone();
    let coverage = fields.remove("coverage").unwrap_or_default();
    for (key, percent) in [
        ("cpu_event_coverage_percent", "EventCoveragePercent"),
        ("gpu_event_coverage_percent", "GpuEventCoveragePercent"),
    ] {
        fields.insert(key.into(), coverage[percent].clone());
    }
    for key in ["cpu_scopes", "gpu_scopes", "script_scopes"] {
        if let Some(Value::Array(scopes)) = fields.get_mut(key) {
            *scopes = scopes.iter().map(scope).collect();
        }
    }
    Ok(fields.into())
}

/// The part of a capture report a reader needs first. The report itself keeps every frame, the
/// full scope rows and every counter.
pub(crate) fn summarize(report: &Value) -> Result<Value> {
    let rows = |key: &str| {
        report[key]
            .as_array()
            .with_context(|| format!("missing {key} in the MicroProfiler report"))
    };
    let frames = rows("frames")?;
    let mut usable = Vec::new();
    for frame in frames {
        let interval = num(&frame["cpu_ms"])?;
        if frame["paused"] == false && frame["incomplete"] == false && interval > 0. {
            usable.push((interval, frame));
        }
    }
    let flagged = |flag: &str| frames.iter().filter(|frame| frame[flag] == true).count();
    let full = |flag: &str| {
        usable
            .iter()
            .filter(|(_, frame)| frame[flag] == false)
            .count()
    };
    let cpu_full = full("cpu_partial");
    let slowest = usable
        .iter()
        .rev()
        .max_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, row)| frame(row))
        .transpose()?;
    let worst = rows("worst_frames")?
        .iter()
        .map(frame)
        .collect::<Result<Vec<_>>>()?;
    let mut counters: Vec<_> = rows("memory_counters")?.iter().collect();
    counters.sort_by_key(|counter| Reverse(counter["value_bytes"].as_u64()));
    let mut summary = json!({
        "place_id": report["place_id"],
        "requested_duration_seconds": report["requested_duration_seconds"],
        "actual_duration_seconds": report["actual_duration_seconds"],
        "frame_count": frames.len(), "usable_timing_frames": usable.len(),
        "event_coverage": {
            "cpu_full_frames": cpu_full, "gpu_full_frames": full("gpu_partial"),
            "paused_frames": flagged("paused"), "incomplete_frames": flagged("incomplete"),
        },
        "frame_interval_ms": interval_times(usable.iter().map(|(ms, _)| *ms).collect()),
        "slowest_frame": slowest, "worst_frames": worst,
        "memory_counter_count": counters.len(),
        "memory_counters": counters.into_iter().take(MEMORY_COUNTERS).collect::<Vec<_>>(),
    });
    if cpu_full < WORST_FRAMES.min(frames.len()) {
        summary["coverage_warning"] = json!(format!(
            "only {cpu_full} of {} frames have full CPU event coverage, too few to fill \
             worst_frames; the other frames give intervals but no complete scope times",
            frames.len()
        ));
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capture_without_usable_frames_keeps_its_counts() {
        let report = json!({
            "frames": [
                {"frame_id": 1, "cpu_ms": 16, "paused": true, "incomplete": false, "cpu_partial": true},
                {"frame_id": 2, "cpu_ms": 0, "paused": false, "incomplete": true, "cpu_partial": true},
            ],
            "worst_frames": [], "memory_counters": [],
        });
        let summary = summarize(&report).unwrap();
        assert_eq!(summary["usable_timing_frames"], 0);
        assert_eq!(summary["event_coverage"]["paused_frames"], 1);
        assert_eq!(summary["event_coverage"]["incomplete_frames"], 1);
        assert!(summary["frame_interval_ms"].is_null() && summary["slowest_frame"].is_null());
        let warning = summary["coverage_warning"].as_str().unwrap();
        assert!(warning.starts_with("only 0 of 2 frames"), "{warning}");
    }
}
