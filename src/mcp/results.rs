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
    /// One short row per member, then the source; with context, the class context and full
    /// records.
    pub records: Vec<Value>,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct TestRecords {
    /// Decoded test records, each with its result status (`pass` or a failure) and evidence.
    /// Each recorded source has `compile`: its `optimize` level, null without the directive, and
    /// whether it is `native`. `compile` is null when the run did not record it.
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
    /// Present when a place was named: `scripts`, one row per script of the open Studio with
    /// `path`, `lines` and, when asked, top-level `symbols` (40 at most, with `symbols_total`
    /// when there are more); `total` scripts, `next_cursor` when rows are left,
    /// `vendored_skipped` for the vendored scripts left out, `drafts`, `not_utf8`, `plugin` and
    /// `stale` as the lsp tools return them. When the place cannot answer, `status` such as
    /// `place-not-connected` with the reason in `error`.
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
    /// `within_noise`; without them both are null. A metric that declares its operations adds
    /// `operations`, `base_ns_per_operation` and `candidate_ns_per_operation`.
    pub groups: Vec<Value>,
    /// `measured` with the control method names, or `unavailable`.
    pub noise: Value,
    pub timing_models: Vec<Value>,
    /// What the comparison cannot show.
    pub limits: String,
    /// Present when a timed source has no `--!optimize 2`, or is `--!native` on the client: how
    /// that makes its timing differ from a live game.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<String>>,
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
    /// One row per requested scope: frames that ran it, calls, milliseconds per such frame
    /// (mean, p50, p95 and max), its longest call and its worst frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Value>,
    /// Physics-step milliseconds per frame as engine, script and total time: mean and worst
    /// frame over the window. `status` is `unavailable` when a scope in `missing_scopes` was
    /// not captured.
    pub physics: Value,
    /// FastCluster work over the window: a one-line verdict, calls and milliseconds per scope,
    /// the worst frame, up to 5 geometry passes with whether each rebuilt, and the calls before
    /// a marker window as `control`. `status` is `unavailable` with a `reason` when no frame has
    /// complete CPU events or the process has no FastCluster timers.
    pub fast_clusters: Value,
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
    /// With scopes, one row per label: scope, known and, when known, its description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scopes: Option<Vec<Value>>,
    /// With query, one page of matches: scope, category and description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches: Option<Vec<Value>>,
    /// Matches over all pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_count: Option<usize>,
    /// Pass as start_match for the next page; absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_match: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
pub(super) struct StatsCapture {
    /// `roblox-stats-memory-v1`.
    pub schema: String,
    /// `SERVER` or `CLIENT`.
    pub side: String,
    /// One snapshot per sample: memory by tag, instance count and frame counters.
    /// `physics_step_with_scripts_ms` is the engine's step plus PreSimulation and PostSimulation
    /// handlers.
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
    /// Project-relative JSON report: every frame with its coverage by thread, the full scope
    /// rows of the worst frames and every leaf memory counter.
    pub report_path: String,
    /// Counts of usable frames with every CPU or GPU event, and of paused and incomplete frames.
    pub event_coverage: Value,
    /// Set when too few frames have full CPU event coverage to fill worst_frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_warning: Option<String>,
    /// The slowest usable frame, whatever its coverage; null when no frame is usable.
    pub slowest_frame: Value,
    /// Up to 5 of the slowest frames with full CPU event coverage: frame IDs, interval, coverage
    /// flags and the top CPU, GPU and script scopes by inclusive milliseconds.
    pub worst_frames: Vec<Value>,
    /// The same block profile_frames returns for this capture.
    pub physics: Value,
    /// The same block profile_frames returns for this capture without a marker.
    pub fast_clusters: Value,
    pub datamodel: String,
    pub studio_id: String,
    /// Set when Studio did not release the staged capture.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_warning: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}
