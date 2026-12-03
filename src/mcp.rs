mod microprofiler_snapshot;
mod profiling;
mod results;
mod studio_stats;

use crate::{api, buffer, luau_check, luau_symbols, offline, project_file, scaffold};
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
use std::{fs, path::PathBuf, sync::Arc};

struct Harness {
    root: PathBuf,
    directory: Arc<cap_std::fs::Dir>,
    tools: ToolRouter<Self>,
}

/// Server instructions: shared rules, then one line per tool group. At most 4,096 characters.
pub(crate) const INSTRUCTIONS: &str = "\
Roblox project tools for the registered project. Paths are project-relative. Results are \
structured JSON with a text copy. Long lists page with a cursor or start line, or save to a \
project file and return its path. A failure is a tool error naming the cause and the fix.

Groups, each with its job, when to use it, its tools in order, what it returns, and the \
better tool nearby:
- Find code: before writing a helper or changing a call, and when a stack frame names a line. \
find_function (name, plain words for the job, or line; scope packages, modules, types, \
services or controllers; detail names, summaries, signatures or source), find_type, then \
source_read for the exact span; project_inspect lists places, services and controllers. \
Returns paths, line ranges and signatures. For literal text use rg; for the module index read \
PACKAGES.md.
- Create code: when a new service, controller, GUI, module or script is needed. \
write_boilerplate returns the new file's path. For type and data edits use `harness types \
write`.
- Check code: after an edit, before review. type_check returns located type errors; \
performance_audit returns static performance findings by rule ID. For correctness, \
replication and style use `harness check source`.
- Engine facts: when a member's access or security is unknown. api_access needs the local API \
dump (`harness api --sync` makes it) and returns restrictions with provenance. For behavior use \
`harness api behavior TOPIC`.
- Test results: after a Studio run saved its log in the project. test_decode returns records, \
pass/fail and whether recorded sources still match disk; test_compare returns paired timing \
deltas marked within or beyond control noise; debug_console pages errors and warnings with \
stack frames. For live console output use the Studio MCP's console tool.
- Live profiling: during a running Studio session, with a studio_id from the Studio MCP. \
microprofiler_snapshot saves a bounded capture as viewer-data and HTML and returns their \
paths; studio_stats samples memory and counters for trends.
- Studio connector calls, in these groups and through the Studio MCP: keep each under 40 \
seconds and start longer work in a spawned thread. Read live state from Instances or the hot \
reload bridge, never from a connector require, which returns a fresh module copy.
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
struct ProjectInspect {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SourceRead {
    /// Project-relative UTF-8 file, up to 8 MiB.
    path: String,
    /// First line, one-based and inclusive. Give both bounds or neither; neither reads from line
    /// 1 until the 12,000-character preview fills.
    #[schemars(range(min = 1))]
    first: Option<usize>,
    /// Last line, inclusive, at or after first.
    #[schemars(range(min = 1))]
    last: Option<usize>,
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
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TypeCheck {
    /// One to 64 project-relative .luau or .lua files.
    #[schemars(length(min = 1, max = 64))]
    paths: Vec<String>,
    /// Project-relative Argon .project.json for the files' place. Needed only when the checkout
    /// holds several.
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
    /// Use before writing a helper, to find one that already does the job, and to map a stack
    /// frame's line to its function. Search by name, by plain words for the job, or by path and
    /// line; scope narrows to packages, modules, types, services or controllers. For type
    /// declarations use find_type, and once you hold path and lines use source_read. Returns up
    /// to 20 matches per page with path, line range and, by detail, a summary, signature or
    /// source.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<luau_symbols::SymbolPage>()
    )]
    async fn find_function(
        &self,
        Parameters(query): Parameters<luau_symbols::FindFunction>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            Ok(CallToolResult::structured(serde_json::to_value(
                luau_symbols::find_function(&root, query)?,
            )?))
        })
        .await
    }

    /// Use when you need a Luau type's shape: a public type to reuse, a type named in an error, or
    /// every type a script declares. Search by name, by script, or both; scope narrows a name
    /// search to one region. For functions use find_function. Returns up to 20 local and exported
    /// aliases and type functions per page with path, line range and declaration.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<luau_symbols::SymbolPage>()
    )]
    async fn find_type(
        &self,
        Parameters(query): Parameters<luau_symbols::FindType>,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            Ok(CallToolResult::structured(serde_json::to_value(
                luau_symbols::find_type(&root, query)?,
            )?))
        })
        .await
    }

    /// Use when a new service, controller, GUI, update, data module, module or script is needed
    /// and no existing file should hold it. Writes the template where the project layout puts it.
    /// For type and data edits use `harness types write` instead. Returns the file's path; a
    /// repeat call returns the same path, and a different existing file is left intact as an
    /// error.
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
        let root = Arc::clone(&self.directory);
        native_call(move || {
            reply::<results::Boilerplate>(
                scaffold::write_boilerplate(
                    &root,
                    input.kind,
                    &input.name,
                    input.place.as_deref(),
                )?,
                false,
            )
        })
        .await
    }

    /// Use after editing Luau, or when a type error is reported, to see type errors in chosen
    /// files. Runs luau-lsp with Roblox definitions and each file's checking mode; an Argon place
    /// mapping resolves requires. For correctness, replication and style use `harness check
    /// source`. Returns up to 100 located diagnostics as a tool error, `clean`, or `unavailable`
    /// with the reason.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::TypeReport>()
    )]
    async fn type_check(&self, Parameters(input): Parameters<TypeCheck>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let result = luau_check::check(&root, &input.paths, input.project.as_deref())?;
            let failed = result["status"] != "clean";
            reply::<results::TypeReport>(result, failed)
        })
        .await
    }

    /// Use at the start of work in a project, or before adding a service or controller, to learn
    /// its places and existing systems. For shared modules read PACKAGES.md, and for one function
    /// use find_function. Returns places, services and controllers with scope and path, and the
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
    async fn project_inspect(&self, Parameters(_): Parameters<ProjectInspect>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || reply::<results::ProjectLayout>(scaffold::inspect(&root, true)?, false))
            .await
    }

    /// Use when you know the file and lines to read, such as after find_function or a
    /// diagnostic. Returns the exact text with digests of the excerpt and the file. Reads up to
    /// 12,000 characters of a file up to 8 MiB; when preview_complete is false, read a narrower
    /// range. To find the lines first, use find_function or find_type.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<results::SourceSpan>()
    )]
    async fn source_read(&self, Parameters(input): Parameters<SourceRead>) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let path = project_file(&root, &input.path)?;
            let span = match (input.first, input.last) {
                (None, None) => None,
                (Some(first), Some(last)) => Some((first, last)),
                _ => anyhow::bail!("supply both first and last, or omit both"),
            };
            reply::<results::SourceSpan>(offline::source_preview(&root, &path, span)?, false)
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
    /// and subject digests with the files the project maps. A run that did not pass, or whose
    /// sources are `stale`, returns as a tool error.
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
                .context("check the saved log, side, script and run")?;
            let passed = records.iter().all(|r| r.result.status == "pass");
            let recorded: Vec<(String, String)> = records
                .iter()
                .flat_map(|r| r.result.sources.iter())
                .map(|s| (s.instance.clone(), s.digest.clone()))
                .collect();
            let freshness = crate::source_digest::freshness(&root, &recorded)?;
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
    let router = Harness::tool_router() + Harness::profiling_tools();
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
