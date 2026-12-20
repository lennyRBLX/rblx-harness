//! Result types behind each tool's output schema. Nested rows stay open JSON; each type names
//! the fields a next step reads, and a reply is checked against its type before it is sent.
#![allow(dead_code)]

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value};

/// Fields a variant adds beyond the declared ones.
type Extra = Map<String, Value>;

#[derive(Deserialize, JsonSchema)]
pub(super) struct AccessRecords {
    /// One record per declaring class: member, class, restrictions, tags and provenance.
    pub records: Vec<Value>,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct TestRecords {
    /// Decoded test records, each with its result status (`pass` or a failure) and evidence.
    pub records: Vec<Value>,
    /// Recorded source digests against Studio: status `current`, `stale`, `unresolved` or
    /// `unrecorded`, the count checked, stale entries with the recorded digest and the current
    /// ones under `studio`, and instance paths that name no script.
    pub freshness: Freshness,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct Freshness {
    pub status: String,
    /// Always `studio`.
    pub source: String,
    pub checked: usize,
    pub stale: Vec<Value>,
    pub unresolved: Vec<Value>,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct ProjectLayout {
    pub root: String,
    /// `new` or `existing`.
    pub project: String,
    pub git: bool,
    /// Whether the rblx-harness checkout is present.
    pub harness: bool,
    /// Place names from manifest.json and the AGENTS.md places block.
    pub places: Vec<String>,
    /// Each service manifest.json declares: name, scope (`shared` or a place), the instance
    /// path organize gives it, kind and category.
    pub services: Vec<Value>,
    /// Each controller, with the same fields as services.
    pub controllers: Vec<Value>,
    /// Service and controller names the harness can install.
    pub harness_assets: Value,
    /// Present when a place was named: its services, controllers and modules read from the
    /// open Studio's tree, each with an instance path, its line count and the top-level symbols
    /// `lsp_symbols` returns, or `status` `place-not-connected` with the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studio: Option<Value>,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct Boilerplate {
    /// Instance path of the script.
    pub path: String,
    /// False when an identical script already existed.
    pub created: bool,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct AuditReport {
    /// `clear`, `advisory`, `failed` or `blocked`.
    pub status: String,
    pub paths: Vec<String>,
    /// Up to 200 findings: path, line, rule id, message and severity.
    pub findings: Vec<Value>,
    pub finding_count: usize,
    /// True when more than 200 findings exist; report_path holds them all.
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_path: Option<String>,
    /// What a static finding proves.
    pub scope: String,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct ConsolePage {
    pub path: String,
    /// Grouped events with first_log_line, last_log_line, count, severity, message and frames.
    /// `source` and each frame read `<instance path>:<line>`, then the function name if known.
    pub events: Vec<Value>,
    /// Pass as start_line for the next page; absent at the end of the log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_line: Option<usize>,
    /// With a place: `named` and the scripts outlined, or `unavailable` and the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<Value>,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct TimingComparison {
    /// Matched workload and metric groups with baseline, candidate and delta. With control arms,
    /// each group adds `noise_us` (spread of the baseline and control averages) and
    /// `within_noise`; without them both are null.
    pub groups: Vec<Value>,
    /// `measured` with the control method names, or `unavailable`.
    pub noise: Value,
    pub timing_models: Vec<Value>,
    /// What the comparison cannot show.
    pub limits: String,
    pub path: String,
    pub side: String,
    pub script: String,
    pub run: String,
    pub baseline: String,
    pub candidate: String,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct FrameReport {
    pub path: String,
    /// `microprofiler`.
    pub source: String,
    pub frame_count: usize,
    /// Interval statistics in milliseconds: mean, p50, p95 and max.
    pub frame_interval_ms: Value,
    pub spike_count: usize,
    /// Marker window and coverage, when a marker was supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct MemoryReport {
    /// `roblox_stats`, `microprofiler` or `microprofiler_counters`.
    pub source: String,
    /// `MB` for Stats, `bytes` for counters.
    pub unit: String,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct Hotspots {
    pub total_cpu_us: u64,
    /// Functions by self time: name, source line, self and inclusive microseconds, caller.
    pub hotspots: Vec<Value>,
    pub omitted_functions: usize,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct Flamegraph {
    /// Drawn image size and clipping counts; the PNG follows as image content.
    pub image: Value,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct ScopeRows {
    /// One row per label: scope, known and, when known, its description.
    pub scopes: Vec<Value>,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct StatsCapture {
    /// `roblox-stats-memory-v1`.
    pub schema: String,
    /// `SERVER` or `CLIENT`.
    pub side: String,
    /// One snapshot per sample: memory by tag, instance count and frame counters.
    pub samples: Vec<Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct Snapshot {
    /// Project-relative viewer-data JSON; pass it to profile_frames or profile_memory.
    pub viewer_data_path: String,
    /// Project-relative HTML export for people.
    pub html_path: String,
    pub datamodel: String,
    pub studio_id: String,
    /// Set when Studio did not release the staged capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_warning: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}
