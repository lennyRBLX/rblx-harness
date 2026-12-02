mod microprofiler_snapshot;
mod profiling;
mod studio_stats;

use crate::{api, buffer, luau_check, luau_symbols, offline, project_file, scaffold};
use anyhow::{Context, Result};
use rmcp::{
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::CallToolResult,
    tool, tool_handler, tool_router,
    transport::stdio,
    ServerHandler, ServiceExt,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::{fs, path::PathBuf, sync::Arc};

struct Harness {
    root: PathBuf,
    directory: Arc<cap_std::fs::Dir>,
    tools: ToolRouter<Self>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProjectInspect {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SourceRead {
    /// Project-relative UTF-8 file path.
    path: String,
    /// First line, inclusive, starting at 1. Supply both bounds or omit both.
    #[schemars(range(min = 1))]
    first: Option<usize>,
    /// Last line, inclusive.
    #[schemars(range(min = 1))]
    last: Option<usize>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ApiAccess {
    /// Roblox class to inspect, including inherited members.
    class_name: String,
    /// Exact, case-sensitive member name, including spaces and punctuation.
    #[schemars(length(min = 1, max = 256))]
    member: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WriteBoilerplate {
    /// Roblox script or module template.
    kind: scaffold::BoilerplateKind,
    /// Script name without an extension. Use ASCII letters and digits, starting with a letter.
    #[schemars(length(min = 1, max = 128))]
    name: String,
    /// Existing place for a service, controller, GUI or tool-handler. Omit for shared source.
    place: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TypeCheck {
    /// One to 64 project-relative .luau or .lua files to analyze.
    #[schemars(length(min = 1, max = 64))]
    paths: Vec<String>,
    /// Project-relative Argon .project.json for this place when the checkout contains several.
    project: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
enum Side {
    Server,
    Client,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TestDecode {
    /// Project-relative path to a saved UTF-8 Studio log.
    path: String,
    side: Side,
    /// Test script identity in the buffer.
    script: String,
    /// Run identity in the buffer.
    run: String,
}

async fn native_call(
    work: impl FnOnce() -> Result<CallToolResult> + Send + 'static,
) -> CallToolResult {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => CallToolResult::structured_error(json!({"error": format!("{error:#}")})),
        Err(error) => CallToolResult::structured_error(json!({"error": error.to_string()})),
    }
}

#[tool_router]
impl Harness {
    /// Locate a Luau function using exactly one of name, description, or a 1-based line. A line lookup requires a path. Description search ranks name, comment and body terms. Returns up to 20 matches with source and inclusive line ranges.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn find_function(
        &self,
        Parameters(query): Parameters<luau_symbols::FindFunction>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            Ok(CallToolResult::structured(luau_symbols::find_function(
                &root, query,
            )?))
        })
        .await
    }

    /// Find local and exported Luau type aliases and type functions by name, by script, or both. Returns source and inclusive line ranges, with up to 20 matches per page.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn find_type(
        &self,
        Parameters(query): Parameters<luau_symbols::FindType>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            Ok(CallToolResult::structured(luau_symbols::find_type(
                &root, query,
            )?))
        })
        .await
    }

    /// Create a Luau file from a Roblox template in the project's source layout. Returns its relative path. Repeating an identical request preserves the file, and a different existing file is left intact.
    #[tool(annotations(
        read_only_hint = false,
        destructive_hint = false,
        idempotent_hint = true,
        open_world_hint = false
    ))]
    async fn write_boilerplate(
        &self,
        Parameters(input): Parameters<WriteBoilerplate>,
    ) -> CallToolResult {
        let root = Arc::clone(&self.directory);
        native_call(move || {
            Ok(CallToolResult::structured(scaffold::write_boilerplate(
                &root,
                input.kind,
                &input.name,
                input.place.as_deref(),
            )?))
        })
        .await
    }

    /// Type-check selected Luau files under their configured checking modes using luau-lsp and Roblox definitions. An Argon place mapping resolves Roblox requires. Returns up to 100 located diagnostics or an unavailable status if analysis cannot finish.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn type_check(&self, Parameters(input): Parameters<TypeCheck>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let result = luau_check::check(&root, &input.paths, input.project.as_deref())?;
            Ok(if result["status"] == "clean" {
                CallToolResult::structured(result)
            } else {
                CallToolResult::structured_error(result)
            })
        })
        .await
    }

    /// Discover places, services, controllers and bundled modules for the current project.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn project_inspect(&self, Parameters(_): Parameters<ProjectInspect>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || Ok(CallToolResult::structured(scaffold::inspect(&root, true)?))).await
    }

    /// Read a source span with its digest. Previews stop at 12,000 characters. Narrow the range when preview_complete is false. Maximum file size is 8 MiB.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn source_read(&self, Parameters(input): Parameters<SourceRead>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let path = project_file(&root, &input.path)?;
            let span = match (input.first, input.last) {
                (None, None) => None,
                (Some(first), Some(last)) => Some((first, last)),
                _ => anyhow::bail!("supply both first and last, or omit both"),
            };
            Ok(CallToolResult::structured(offline::source_preview(
                &root, &path, span,
            )?))
        })
        .await
    }

    /// Look up one member's inherited access restrictions and provenance in the local Roblox API cache. Requires an existing API dump.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn api_access(&self, Parameters(input): Parameters<ApiAccess>) -> CallToolResult {
        native_call(move || {
            let records = api::member_evidence(&input.class_name, &input.member)?;
            Ok(CallToolResult::structured(json!({"records": records})))
        })
        .await
    }

    /// Decode one test run from a saved Studio log up to 8 MiB. Returns records and pass/fail counts. A non-passing run returns its evidence as a tool error.
    #[tool(annotations(
        read_only_hint = true,
        destructive_hint = false,
        open_world_hint = false
    ))]
    async fn test_decode(&self, Parameters(input): Parameters<TestDecode>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let file = project_file(&root, &input.path)?;
            let side = match input.side {
                Side::Server => "SERVER",
                Side::Client => "CLIENT",
            };
            let mut collector =
                buffer::Collector::new(Some((side.into(), input.script, input.run)));
            collector.feed(&fs::read_to_string(file)?);
            let records = collector
                .finish()
                .context("check the saved log, side, script and run")?;
            let passed = records.iter().all(|r| r.result.status == "pass");
            let value = json!({"records": records});
            Ok(if passed {
                CallToolResult::structured(value)
            } else {
                CallToolResult::structured_error(value)
            })
        })
        .await
    }
}

#[tool_handler(name = "rblx-harness", router = self.tools)]
impl ServerHandler for Harness {}

pub(crate) fn serve(root: PathBuf) -> Result<i32> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let directory = Arc::new(cap_std::fs::Dir::open_ambient_dir(
            &root,
            cap_std::ambient_authority(),
        )?);
        let tools = Harness::tool_router() + Harness::profiling_tools();
        let server = Harness {
            root,
            directory,
            tools,
        }
        .serve(stdio())
        .await?;
        if let rmcp::service::QuitReason::JoinError(error) = server.waiting().await? {
            return Err(error.into());
        }
        Ok(0)
    })
}
