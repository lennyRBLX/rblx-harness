use super::{microprofiler_snapshot, native_call, reply, results, studio_stats, Harness};
use crate::{diagnostics_mcp, profile};
use anyhow::{ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rmcp::{
    handler::server::{common::schema_for_output, wrapper::Parameters},
    model::{CallToolResult, ContentBlock},
    tool, tool_router,
};
use schemars::JsonSchema;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum ProfileFormat {
    /// Script Profiler v2 JSON: widths are inclusive sampled CPU time.
    Script,
    /// MicroProfiler viewer-data JSON: widths are completed scope time on one CPU thread.
    Microprofiler,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Flamegraph {
    /// Project-relative Script Profiler v2 JSON or MicroProfiler viewer-data JSON.
    path: String,
    /// Which profiler wrote the file.
    format: ProfileFormat,
    /// Zero-based MicroProfiler CPU thread. Default: the non-GPU thread with the most scope
    /// time. Not with script.
    thread: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Hotspots {
    /// Project-relative Script Profiler v2 JSON.
    path: String,
    /// Functions to return, 1 to 100. Default 25.
    #[schemars(range(min = 1, max = 100))]
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ScopeNames {
    /// 1 to 32 exact timer labels from a capture, each 1 to 256 bytes; a leading `$` is ignored.
    #[schemars(length(min = 1, max = 32))]
    scopes: Vec<String>,
}

impl Harness {
    async fn project_report<T: DeserializeOwned + 'static>(
        &self,
        inspect: impl FnOnce(&Path) -> Result<Value> + Send + 'static,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || reply::<T>(inspect(&root)?, false)).await
    }
}

#[tool_router(router = profiling_tools, vis = "pub(super)")]
impl Harness {
    /// Use after editing Luau on a hot path, or when reviewing performance, to flag costly source
    /// patterns in chosen Studio scripts. Static rules only: measure with a capture before
    /// claiming a cost or a gain, and use `harness check studio` for correctness and style.
    /// Returns findings with instance path, line, rule ID and severity, up to 200 inline and the
    /// rest in report_path.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::AuditReport>()
    )]
    async fn performance_audit(
        &self,
        Parameters(input): Parameters<diagnostics_mcp::PerformanceAudit>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let report = diagnostics_mcp::performance_audit(&root, input)?;
            let failed = matches!(report["status"].as_str(), Some("blocked" | "failed"));
            reply::<results::AuditReport>(report, failed)
        })
        .await
    }

    /// Use when a saved Studio output log holds errors or warnings to trace, such as after a
    /// failed playtest. Groups identical events and gives first/last log lines, counts, and
    /// Luau frames as instance path and line; with a place open in Studio, each frame names its
    /// enclosing function. Read the lines with the Studio MCP's script_read. Pass next_line as
    /// start_line for the next page. For live output use the Studio MCP's console tool.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::ConsolePage>()
    )]
    async fn debug_console(
        &self,
        Parameters(input): Parameters<diagnostics_mcp::DebugConsole>,
    ) -> CallToolResult {
        self.project_report::<results::ConsolePage>(move |root| {
            diagnostics_mcp::debug_console(root, input)
        })
        .await
    }

    /// Use when one saved test run timed a baseline and a candidate and you must say which is
    /// faster. Matches the two arms by workload and metric inside the same run. For pass or fail
    /// use test_decode. Returns per-group deltas, timing models and the limits of the
    /// comparison.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::TimingComparison>()
    )]
    async fn test_compare(
        &self,
        Parameters(input): Parameters<diagnostics_mcp::TestCompare>,
    ) -> CallToolResult {
        self.project_report::<results::TimingComparison>(move |root| {
            diagnostics_mcp::test_compare(root, input)
        })
        .await
    }

    /// Use first on a saved MicroProfiler viewer-data capture, to find frame spikes or measure a
    /// marked workload window. Supply a marker to bound the window and check its coverage. To
    /// attribute a frame's time next, use profile_flamegraph. Returns frame intervals in
    /// milliseconds, spikes with frame IDs, markers and the window.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::FrameReport>()
    )]
    async fn profile_frames(
        &self,
        Parameters(input): Parameters<profile::frame_mcp::FrameArgs>,
    ) -> CallToolResult {
        self.project_report::<results::FrameReport>(move |root| {
            profile::frame_mcp::frames(root, &input)
        })
        .await
    }

    /// Use when a saved capture must answer how much memory a category holds or how it grew:
    /// viewer-data counters, studio_stats JSON or an archived Counters CSV. Supply baseline_path
    /// to compare two captures of the same source; deltas are candidate minus baseline. For a new
    /// sample use studio_stats or microprofiler_snapshot. Returns totals and the top tags or
    /// counters, in MB for Stats and bytes for counters.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::MemoryReport>()
    )]
    async fn profile_memory(
        &self,
        Parameters(input): Parameters<profile::frame_mcp::MemoryArgs>,
    ) -> CallToolResult {
        self.project_report::<results::MemoryReport>(move |root| {
            profile::frame_mcp::memory(root, &input)
        })
        .await
    }

    /// Use on a saved Script Profiler v2 export when you must name the Luau functions that cost
    /// the most CPU. Ranks by sampled self time, with inclusive time, caller and source line.
    /// For a picture of call paths use profile_flamegraph. Returns up to limit functions and the
    /// count omitted.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::Hotspots>()
    )]
    async fn script_hotspots(&self, Parameters(input): Parameters<Hotspots>) -> CallToolResult {
        self.project_report::<results::Hotspots>(move |root| {
            profile::script_mcp::script_hotspots(root, &input.path, input.limit.unwrap_or(25))
        })
        .await
    }

    /// Use when a saved capture's time must be seen by call path: which scopes or functions fill
    /// a frame. Script widths are inclusive sampled CPU; MicroProfiler widths are completed scope
    /// time on one non-GPU thread. For a ranked list use script_hotspots. Returns a PNG with its
    /// size and clipping counts.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::Flamegraph>()
    )]
    async fn profile_flamegraph(
        &self,
        Parameters(input): Parameters<Flamegraph>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let (summary, png) = match input.format {
                ProfileFormat::Script => {
                    ensure!(
                        input.thread.is_none(),
                        "thread selects a MicroProfiler event thread"
                    );
                    profile::script_mcp::script_flamegraph(&root, &input.path)?
                }
                ProfileFormat::Microprofiler => {
                    profile::script_mcp::microprofiler_flamegraph(&root, &input.path, input.thread)?
                }
            };
            let mut result = reply::<results::Flamegraph>(summary, false)?;
            result
                .content
                .push(ContentBlock::image(STANDARD.encode(png), "image/png"));
            Ok(result)
        })
        .await
    }

    /// Use when a capture shows engine timer labels you cannot explain. Looks each up in the
    /// vendored MicroProfiler scope reference. For your own code's cost use profile_flamegraph.
    /// Returns, per label, whether it is known and what it measures.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::ScopeRows>()
    )]
    async fn microprofiler_scopes(
        &self,
        Parameters(input): Parameters<ScopeNames>,
    ) -> CallToolResult {
        native_call(move || {
            ensure!(
                (1..=32).contains(&input.scopes.len()),
                "supply 1 to 32 scope names"
            );
            let mut rows = Vec::new();
            for scope in input.scopes {
                ensure!(
                    !scope.trim().is_empty() && scope.len() <= 256,
                    "scope names must be 1 to 256 bytes"
                );
                let label = scope.strip_prefix('$').unwrap_or(&scope);
                let reference = profile::scope_lookup(label);
                let mut row = reference.unwrap_or_else(|| json!({}));
                row["known"] = json!(row.get("description").is_some());
                row["scope"] = json!(scope);
                rows.push(row);
            }
            reply::<results::ScopeRows>(json!({"scopes": rows}), false)
        })
        .await
    }

    /// Use during a running Studio session to sample memory, instance count and frame counters
    /// for trends across checkpoints. Needs the studio_id from the Studio MCP and the side. For
    /// per-category memory inside a profiling window use microprofiler_snapshot. Returns one
    /// snapshot per sample.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = true
        ),
        output_schema = schema_for_output::<results::StatsCapture>()
    )]
    async fn studio_stats(
        &self,
        Parameters(input): Parameters<studio_stats::Sample>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            crate::session_start::ensure_ready(&root)?;
            reply::<results::StatsCapture>(studio_stats::sample(input)?, false)
        })
        .await
    }

    /// Use during a running Studio session to capture a frame-time window, or to save a test
    /// runner's window. Needs the studio_id from the Studio MCP; limits are 0.05 to 5 seconds and
    /// 1 to 256 frames, or runner_path and run_id. Saves viewer-data JSON and HTML under
    /// .harness/captures; read them with profile_frames. Returns both paths, frame intervals,
    /// worst-frame scope analysis and leaf memory counters.
    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = true
        ),
        output_schema = schema_for_output::<results::Snapshot>()
    )]
    async fn microprofiler_snapshot(
        &self,
        Parameters(input): Parameters<microprofiler_snapshot::Snapshot>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            crate::session_start::ensure_ready(&root)?;
            reply::<results::Snapshot>(microprofiler_snapshot::capture(&root, input)?, false)
        })
        .await
    }
}
