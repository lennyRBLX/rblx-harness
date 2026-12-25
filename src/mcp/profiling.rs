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
use serde_json::Value;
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
    /// marked workload window. Supply a marker to bound the window and check its coverage, and
    /// scopes to read the per-frame cost of several timed scopes in one call. To attribute a
    /// frame's time next, use profile_flamegraph. Returns frame intervals in milliseconds, up to
    /// 32 spikes with frame IDs, markers, the window, a physics block that splits the physics
    /// step into engine and script time, and a fast_clusters block that counts avatar and skinned
    /// mesh updates and tells geometry rebuilds from checks.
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

    /// Use when a capture shows engine timer labels you cannot explain. Pass exact labels as
    /// scopes, or words as query to find scopes in the vendored MicroProfiler scope reference by
    /// name or explanation. For your own code's cost use profile_flamegraph. Returns, per label,
    /// whether it is known and what it measures; per query, a page of matching scopes with what
    /// each measures.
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
        Parameters(input): Parameters<profile::frame_mcp::scopes::ScopeArgs>,
    ) -> CallToolResult {
        native_call(move || {
            reply::<results::ScopeRows>(profile::frame_mcp::scopes::report(input)?, false)
        })
        .await
    }

    /// Use during a running Studio session to sample memory, instance count and frame counters
    /// for trends across checkpoints. Needs the studio_id from the Studio MCP and the side. For
    /// per-category memory inside a profiling window capture with microprofiler_snapshot and read
    /// its saved file with profile_memory. Returns one
    /// snapshot per sample. physics_step_with_scripts_ms also counts PreSimulation and
    /// PostSimulation handlers; for engine and script time apart, read the physics block of
    /// microprofiler_snapshot.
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
    /// 1 to 256 frames, or runner_path and run_id. Saves viewer-data JSON, HTML and the full
    /// report under .harness/captures; read every frame with profile_frames and every counter
    /// with profile_memory. Returns a summary: the paths, frame intervals, event coverage counts,
    /// the worst frames that have every CPU event with their top scopes, the largest memory
    /// counters, a physics block that splits the physics step into engine and script time, and a
    /// fast_clusters block that counts avatar and skinned mesh updates and tells geometry rebuilds
    /// from checks.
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
