use super::{microprofiler_snapshot, native_call, studio_stats, Harness};
use crate::{diagnostics_mcp, profile};
use anyhow::{ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock},
    tool, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum ProfileFormat {
    Script,
    Microprofiler,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Flamegraph {
    /// Project-relative Script Profiler v2 JSON or MicroProfiler HTML, .gprx or viewer-data JSON.
    path: String,
    /// Select script samples or MicroProfiler scope events.
    format: ProfileFormat,
    /// Zero-based MicroProfiler CPU thread index. Defaults to the non-GPU thread with the most covered scope time.
    thread: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Hotspots {
    /// Project-relative path to a Script Profiler v2 JSON file.
    path: String,
    /// Maximum functions to return, from 1 to 100. Defaults to 25.
    #[schemars(range(min = 1, max = 100))]
    limit: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ScopeNames {
    /// Exact engine timer labels observed in a MicroProfiler capture.
    #[schemars(length(min = 1, max = 32))]
    scopes: Vec<String>,
}

impl Harness {
    async fn project_report(
        &self,
        inspect: impl FnOnce(&Path) -> Result<Value> + Send + 'static,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || Ok(CallToolResult::structured(inspect(&root)?))).await
    }
}

#[tool_router(router = profiling_tools, vis = "pub(super)")]
impl Harness {
    /// Run the harness's Luau performance rules on selected project files. Returns static findings with source locations and rule IDs. Use a capture to measure the cost of a finding.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn performance_audit(
        &self,
        Parameters(input): Parameters<diagnostics_mcp::PerformanceAudit>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let report = diagnostics_mcp::performance_audit(&root, input)?;
            Ok(if report["status"] == "blocked" {
                CallToolResult::structured_error(report)
            } else {
                CallToolResult::structured(report)
            })
        })
        .await
    }

    /// Read errors, warnings and their Luau stack frames from a saved Studio console log. Use the returned line cursor to continue.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn debug_console(
        &self,
        Parameters(input): Parameters<diagnostics_mcp::DebugConsole>,
    ) -> CallToolResult {
        self.project_report(move |root| diagnostics_mcp::debug_console(root, input))
            .await
    }

    /// Compare baseline and candidate timing arms in one saved harness test run, matched by workload and metric. Returns measured deltas and relevant comparison limits.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn test_compare(
        &self,
        Parameters(input): Parameters<diagnostics_mcp::TestCompare>,
    ) -> CallToolResult {
        self.project_report(move |root| diagnostics_mcp::test_compare(root, input))
            .await
    }

    /// Inspect frame intervals, spikes and scope names from a saved MicroProfiler dump. Supply a marker to measure its workload window and check capture coverage.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn profile_frames(
        &self,
        Parameters(input): Parameters<profile::frame_mcp::FrameArgs>,
    ) -> CallToolResult {
        self.project_report(move |root| profile::frame_mcp::frames(root, &input))
            .await
    }

    /// Summarize memory usage in Stats captures, MicroProfiler dumps or Counters CSV. Supply baseline_path to compare two captures of the same kind and rank category growth. Deltas are candidate minus baseline, in MB for Stats and R0FL or bytes for LibMP and Counters CSV.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn profile_memory(
        &self,
        Parameters(input): Parameters<profile::frame_mcp::MemoryArgs>,
    ) -> CallToolResult {
        self.project_report(move |root| profile::frame_mcp::memory(root, &input))
            .await
    }

    /// Rank Luau functions by sampled self time and inspect inclusive time, caller and source location from a Script Profiler v2 export.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn script_hotspots(&self, Parameters(input): Parameters<Hotspots>) -> CallToolResult {
        self.project_report(move |root| {
            profile::script_mcp::script_hotspots(root, &input.path, input.limit.unwrap_or(25))
        })
        .await
    }

    /// Render an inline PNG flamegraph. Script Profiler widths show inclusive sampled CPU time. MicroProfiler widths aggregate completed scope durations by call path on one non-GPU thread. Returns image and capture metadata.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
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
            let mut result = CallToolResult::structured(summary);
            result
                .content
                .push(ContentBlock::image(STANDARD.encode(png), "image/png"));
            Ok(result)
        })
        .await
    }

    /// Look up observed MicroProfiler timer labels in the harness's engine-scope reference. Returns possible causes and follow-up checks. These are hypotheses for the measured window.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn microprofiler_scopes(
        &self,
        Parameters(input): Parameters<ScopeNames>,
    ) -> CallToolResult {
        native_call(move || {
            ensure!((1..=32).contains(&input.scopes.len()), "supply 1 to 32 scope names");
            let mut rows = Vec::new();
            for scope in input.scopes {
                ensure!(!scope.trim().is_empty() && scope.len() <= 256, "scope names must be 1 to 256 bytes");
                let label = scope.strip_prefix('$').unwrap_or(&scope);
                let (category, hypothesis, advice) = profile::scope_lookup(label);
                let container = profile::CONTAINERS.contains(&label);
                rows.push(json!({
                    "scope": scope, "known": category != "void" || container, "container": container,
                    "category": (category != "void").then_some(category),
                    "hypothesis": (category != "void").then_some(hypothesis),
                    "follow_up": (!matches!(advice, "void" | "advice|void")).then_some(advice),
                }));
            }
            Ok(CallToolResult::structured(json!({"scopes": rows})))
        }).await
    }

    /// Sample memory usage, instance count and frame counters in an explicitly selected, running Studio client or server. Returns a roblox-stats-memory-v1 capture. Sampled counters describe the observation times.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = true
    ))]
    async fn studio_stats(
        &self,
        Parameters(input): Parameters<studio_stats::Sample>,
    ) -> CallToolResult {
        native_call(move || Ok(CallToolResult::structured(studio_stats::sample(input)?))).await
    }

    /// Read recent CPU frame intervals and frame IDs from the selected Studio MicroProfiler buffer. Select Edit, Client or Server. Requires captured frames in that datamodel.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = true
    ))]
    async fn microprofiler_snapshot(
        &self,
        Parameters(input): Parameters<microprofiler_snapshot::Snapshot>,
    ) -> CallToolResult {
        native_call(move || {
            Ok(CallToolResult::structured(microprofiler_snapshot::capture(
                input,
            )?))
        })
        .await
    }
}
