mod lsp_tools;
mod microprofiler_snapshot;
mod profiling;
mod results;
mod studio_stats;

use crate::{api, buffer, project_file, scaffold};
use anyhow::{Context, Result};
use rmcp::{
    handler::server::{common::schema_for_output, router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::stdio,
    ServerHandler, ServiceExt,
};
use schemars::JsonSchema;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

struct Harness {
    root: PathBuf,
    tools: ToolRouter<Self>,
}

/// Server instructions: shared rules, then one line per tool group. At most 4,096 characters.
pub(crate) const INSTRUCTIONS: &str = "\
Roblox project tools for the registered project. Paths are project-relative. Results are \
structured JSON with a text copy. Long lists page with a cursor or start line, or save to a \
project file and return its path. A failure is a tool error naming the cause and the fix.

Groups, each with its job, when to use it, its tools in order, what it returns, and the \
better tool nearby:
- Find code: at the start of work and before adding a system. project_inspect lists places, \
services and controllers, and with a place adds its Studio scripts with line counts and \
top-level symbols. To \
find a helper or type use lsp_symbols; to read lines use the Studio MCP's script_read.
- Create code: when a new service, controller, GUI, module or script is needed. \
write_boilerplate returns the new script's path. For type and data edits use `harness types \
write`.
- Check code: after an edit, before review. performance_audit returns static performance \
findings by rule ID for Studio scripts. For type errors and lints use lsp_diagnostics; for \
correctness, replication and style use `harness check studio --only FAMILIES`.
- Language server: for scripts in an open Studio place, by instance path and 1-based line \
and column. lsp_diagnostics returns type errors and lints; lsp_symbols finds declarations and \
outlines; lsp_navigate follows definitions, references, calls and requires; lsp_inspect reads \
hover types and doc comments, signatures, completions and hints; lsp_edit previews or applies \
renames and code actions in one Studio batch. A closed place answers place-not-connected.
- Engine facts: when a member's access or security is unknown. api_access needs the local API \
dump (`harness api --sync` makes it) and returns restrictions with provenance. For behavior use \
`harness api behavior TOPIC`.
- Test results: after a Studio run saved its log in the project. test_decode returns records, \
pass/fail and whether recorded sources still match Studio; test_compare returns paired timing \
deltas marked within or beyond control noise; debug_console pages errors and warnings with \
stack frames by instance path and line, naming each frame's function when given a place. For \
live console output use the Studio MCP's console tool.
- Live profiling: during a running Studio session, with a studio_id from the Studio MCP. \
microprofiler_snapshot saves a bounded capture as viewer-data and HTML and returns their \
paths; studio_stats samples memory and counters for trends.
- Studio connector calls, in these groups and through the Studio MCP: keep each under 40 \
seconds and start longer work in a spawned thread. Read live state from Instances or the hot \
reload bridge, never from a connector require, which returns a separate copy that may predate \
your last edit.
- Saved profiles: once a capture file exists. profile_frames finds spikes and marker windows, \
profile_flamegraph or script_hotspots attribute time, profile_memory reads memory, \
microprofiler_scopes explains engine labels. Each returns numbers with units and frame IDs.";

/// Check a result against its declared type, then send it as structured content.
fn reply<T: DeserializeOwned>(value: Value, failed: bool) -> Result<CallToolResult> {
    serde_json::from_value::<T>(value.clone())
        .context("the harness built a result that breaks its output schema")?;
    Ok(if failed {
        CallToolResult::structured_error(value)
    } else {
        CallToolResult::structured(value)
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ProjectInspect {
    /// Place name from the AGENTS.md places block. When set, the result adds that place's
    /// services, controllers and modules from the open Studio with their line counts and
    /// top-level symbols.
    #[schemars(length(min = 1, max = 128))]
    place: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ApiAccess {
    /// Roblox class name, such as Players; inherited members count.
    #[schemars(length(min = 1, max = 256))]
    class_name: String,
    /// Exact, case-sensitive member name, including spaces and punctuation.
    #[schemars(length(min = 1, max = 256))]
    member: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WriteBoilerplate {
    /// Template to write.
    kind: scaffold::BoilerplateKind,
    /// Script name without an extension: ASCII letters and digits, starting with a letter.
    #[schemars(length(min = 1, max = 128))]
    name: String,
    /// Existing place for a service, controller, GUI or tool-handler. Omit for shared source.
    #[schemars(length(min = 1, max = 128))]
    place: Option<String>,
    /// Studio id from list_roblox_studios. The script is created in that Studio's stopped Edit
    /// place in one batch.
    #[schemars(length(min = 1, max = 128))]
    studio_id: String,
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
    /// Project-relative saved Studio log, UTF-8, up to 8 MiB.
    path: String,
    /// Side that printed the run.
    side: Side,
    /// Test script name printed in the buffer, such as JestDriver.
    #[schemars(length(min = 1, max = 256))]
    script: String,
    /// Run ID printed in the buffer.
    #[schemars(length(min = 1, max = 256))]
    run: String,
    /// Studio id from list_roblox_studios. Freshness compares the recorded digests with that
    /// Studio's stopped Edit scripts; a run that recorded digests needs it.
    #[schemars(length(min = 1, max = 128))]
    studio_id: Option<String>,
}

async fn native_call(
    work: impl FnOnce() -> Result<CallToolResult> + Send + 'static,
) -> CallToolResult {
    let message = match tokio::task::spawn_blocking(work).await {
        Ok(Ok(result)) => return result,
        Ok(Err(error)) => format!("{error:#}"),
        Err(error) => error.to_string(),
    };
    CallToolResult::error(vec![ContentBlock::text(message)])
}

#[tool_router]
impl Harness {
    /// Use when a new service, controller, GUI, update, data module, module or script is needed
    /// and no existing script should hold it. Creates the template in the Studio named by
    /// studio_id where the place layout puts it. For type and data edits use `harness types
    /// write` instead. Returns the instance path; a repeat call returns the same path, and a
    /// different existing script is left intact as an error.
    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::Boilerplate>()
    )]
    async fn write_boilerplate(
        &self,
        Parameters(input): Parameters<WriteBoilerplate>,
    ) -> CallToolResult {
        native_call(move || {
            let written = scaffold::write_boilerplate_studio(
                &crate::studio_write::StudioTarget {
                    studio_id: input.studio_id,
                    mcp_cmd: None,
                },
                input.kind,
                &input.name,
                input.place.as_deref(),
            )?;
            reply::<results::Boilerplate>(written, false)
        })
        .await
    }

    /// Use at the start of work in a project, or before adding a service or controller, to learn
    /// its places and existing systems. Name a place to add its services, controllers and
    /// modules from the open Studio with their line counts and top-level symbols; for one symbol use
    /// lsp_symbols. Returns places, services and controllers with scope and path, and the
    /// services and controllers the harness can install.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::ProjectLayout>()
    )]
    async fn project_inspect(
        &self,
        Parameters(input): Parameters<ProjectInspect>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let mut layout = scaffold::inspect(&root)?;
            if let Some(place) = input.place {
                layout["studio"] = crate::lsp::studio_layout(&root, &place);
            }
            reply::<results::ProjectLayout>(layout, false)
        })
        .await
    }

    /// Use before calling a Roblox member whose security, context or deprecation you do not
    /// know. Looks up one member, inherited ones included, in the local API dump; run `harness
    /// api --sync` when the dump is missing. For engine behavior use `harness api behavior
    /// TOPIC`. Returns each declaring class's restrictions, tags and provenance.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::AccessRecords>()
    )]
    async fn api_access(&self, Parameters(input): Parameters<ApiAccess>) -> CallToolResult {
        native_call(move || {
            let records = api::member_evidence(&input.class_name, &input.member)?;
            reply::<results::AccessRecords>(json!({"records": records}), false)
        })
        .await
    }

    /// Use after a Studio test run printed its result buffer to a saved log in the project.
    /// Decodes one run by side, script and run ID from a log up to 8 MiB. For timing pairs in the
    /// same run use test_compare; for errors outside the buffer use debug_console. Returns the
    /// records with pass and fail counts and `freshness`, which compares the run's recorded spec
    /// and subject digests with the scripts in the Studio named by studio_id. A run that did not
    /// pass, or whose sources are `stale`, returns as a tool error.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::TestRecords>()
    )]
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
                .map_err(|e| match e.to_string().as_str() {
                    "missing output" => anyhow::anyhow!("missing output{}", buffer::missing_hint(side)),
                    _ => e,
                })
                .context("check the saved log, side, script and run")?;
            let passed = records.iter().all(|r| r.result.status == "pass");
            let recorded: Vec<(String, String)> = records
                .iter()
                .flat_map(|r| r.result.sources.iter())
                .map(|s| (s.instance.clone(), s.digest.clone()))
                .collect();
            let freshness = match input.studio_id {
                _ if recorded.is_empty() => crate::source_digest::unrecorded("studio"),
                Some(studio_id) => {
                    let target = crate::studio_write::StudioTarget {
                        studio_id,
                        mcp_cmd: None,
                    };
                    crate::source_digest::studio_freshness(&mut target.connect()?, &recorded)
                        .context("read current digests from Studio")?
                }
                None => anyhow::bail!(
                    "the run recorded source digests; pass studio_id to compare them with Studio"
                ),
            };
            let stale = freshness["status"] == "stale";
            reply::<results::TestRecords>(
                json!({"records": records, "freshness": freshness}),
                !passed || stale,
            )
        })
        .await
    }
}

#[tool_handler(router = self.tools)]
impl ServerHandler for Harness {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "rblx-harness",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS.to_string())
    }
}

/// Each tool's name and description, in router order.
pub(crate) fn tools() -> Vec<(String, String)> {
    let router = Harness::tool_router() + Harness::profiling_tools() + Harness::lsp_tools();
    let mut tools: Vec<_> = router
        .list_all()
        .into_iter()
        .map(|tool| {
            let description = tool.description.as_deref().unwrap_or_default().to_string();
            (tool.name.to_string(), description)
        })
        .collect();
    tools.sort();
    tools
}

/// `harness mcp --list`: the server instructions and each tool as clients see it.
pub(crate) fn listing() -> Value {
    let router = Harness::tool_router() + Harness::profiling_tools() + Harness::lsp_tools();
    let mut tools: Vec<_> = router.list_all();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    json!({
        "server": {"name": "rblx-harness", "version": env!("CARGO_PKG_VERSION"),
                   "build": crate::version()},
        "instructions": INSTRUCTIONS,
        "tools": tools,
    })
}

pub(crate) fn serve(root: PathBuf) -> Result<i32> {
    crate::session_start::run_quiet(&root, true);
    if crate::session_start::is_project(&root)
        && std::env::var("RBLX_HARNESS_TESTING").as_deref() != Ok("1")
    {
        crate::lsp::attach_in_background(root.clone());
        // The session's Studio baseline for `inspect diff --studio`, held in broker memory.
        let project = root.clone();
        std::thread::spawn(move || {
            let _ = crate::lsp::snapshot(&project, &crate::lsp::session_key(), None);
        });
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let tools = Harness::tool_router() + Harness::profiling_tools() + Harness::lsp_tools();
        let server = Harness {
            root,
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
