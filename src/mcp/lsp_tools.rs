//! Language-server tools: each call goes to the project's luau-lsp broker, which syncs the
//! place's scripts from Studio and asks that place's server.
use super::{native_call, reply, Harness};
use crate::lsp;
use rmcp::{
    handler::server::{common::schema_for_output, wrapper::Parameters},
    model::CallToolResult,
    tool, tool_router,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// A broker answer: the place, plugin state and sync counts, plus the feature's own fields.
#[derive(Deserialize, JsonSchema)]
#[allow(dead_code)]
pub(super) struct LspReport {
    /// Place name from the AGENTS.md places block.
    pub place: String,
    /// `connected` when the companion plugin has sent the place's instance tree, else
    /// `waiting` or `unreachable`; without it cross-script require types are missing.
    pub plugin: String,
    /// Documents opened, changed and closed by this call's Studio sync, the open count and ms.
    pub sync: Value,
    /// Scripts read as open editor drafts, which differ from the stored source. Absent without
    /// any; at most 50, with `drafts_total` when there are more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafts: Option<Vec<String>>,
    /// Scripts left out because their text is not UTF-8. Absent without any; at most 50, with
    /// `not_utf8_total` when there are more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_utf8: Option<Vec<String>>,
    /// Feature fields: `items` rows name scripts by instance path with 1-based line and column.
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Diagnostics {
    /// Place name from the AGENTS.md places block; omit when the project has one place.
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<String>,
    /// Instance paths joined with `/` from the service, such as ServerScriptService/Main, JSON
    /// arrays of names, or dot paths that match one script. Omit to check every script.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 256))]
    paths: Option<Vec<String>>,
    /// Diagnostics to return, 1 to 500. Default 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 500))]
    limit: Option<usize>,
    /// Return only diagnostics that are not in the session baseline, and fail only on new
    /// errors. Rows carry `new` whenever a baseline is held.
    #[serde(skip_serializing_if = "Option::is_none")]
    new_only: Option<bool>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum SymbolKind {
    /// Symbols across the place matching query, after the scripts whose name contains it
    /// (with their line counts).
    Workspace,
    /// The outline of one script: its functions, types and top-level names, in short rows
    /// that page with cursor.
    Document,
    /// Foldable line ranges of one script.
    Folding,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Symbols {
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<String>,
    kind: SymbolKind,
    /// Script instance path, for document and folding.
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    /// Name fragment for workspace; empty lists every symbol.
    #[serde(skip_serializing_if = "Option::is_none")]
    query: Option<String>,
    /// For document: list every symbol, local variables and parameters included.
    #[serde(skip_serializing_if = "Option::is_none")]
    all: Option<bool>,
    /// For document: the next_cursor of the page before.
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<usize>,
    /// Rows to return, 1 to 500. Default 100; for document, as many as fit a page.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 500))]
    limit: Option<usize>,
}

#[derive(Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum NavigateKind {
    /// The default.
    #[default]
    Definition,
    TypeDefinition,
    /// Every use, the declaration included.
    References,
    /// Functions that call the function at the position.
    IncomingCalls,
    /// Functions the function at the position calls.
    OutgoingCalls,
    /// Require targets and other links in the script; needs no position.
    Links,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Navigate {
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<String>,
    #[serde(default)]
    kind: NavigateKind,
    /// Script instance path, such as ReplicatedStorage/Modules/Inventory.
    path: String,
    /// The symbol's name, such as add or Inventory.add: with line, its use on that line;
    /// alone, its declaration in the script. Not with column or links.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 256))]
    name: Option<String>,
    /// 1-based line of the symbol. Not with links.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    line: Option<usize>,
    /// 1-based column, counted in characters, instead of name. It must stand on a name.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    column: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 500))]
    limit: Option<usize>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum InspectKind {
    /// Type and doc comments (Moonwave `---` and `--[=[ ]=]`) at the position.
    Hover,
    /// Signatures of the call around the position.
    SignatureHelp,
    /// Inferred type and parameter-name hints over lines line to end_line.
    InlayHints,
    /// Completions at the position, filtered by the word before it.
    Completion,
    /// Color3 values in the script.
    Colors,
    /// Semantic token types over lines line to end_line.
    SemanticTokens,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Inspect {
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<String>,
    kind: InspectKind,
    /// Script instance path.
    path: String,
    /// A name at the position, such as add or Inventory.add, instead of column. With line, its
    /// use on that line; alone, its declaration in the script. signature_help takes the line
    /// of a call; completion completes the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 256))]
    name: Option<String>,
    /// 1-based line: the position for hover, signature_help and completion, the first line
    /// for inlay_hints and semantic_tokens (default 1).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    line: Option<usize>,
    /// 1-based column in characters, for hover, signature_help and completion. For hover it
    /// must stand on a name.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    column: Option<usize>,
    /// Last line, inclusive, for inlay_hints and semantic_tokens. Default: the script's end.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    end_line: Option<usize>,
    /// Rows to return, 1 to 500. Default 50.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 500))]
    limit: Option<usize>,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum EditKind {
    /// Rename the symbol at the position in every script that uses it.
    Rename,
    /// Quick fixes and refactors for the range.
    CodeActions,
}

#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Edit {
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<String>,
    kind: EditKind,
    /// Script instance path.
    path: String,
    /// 1-based line of the symbol or range start.
    #[schemars(range(min = 1))]
    line: usize,
    /// 1-based column in characters.
    #[schemars(range(min = 1))]
    column: usize,
    /// Range end for code_actions. Default: the start.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    end_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    end_column: Option<usize>,
    /// New name, for rename.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 256))]
    new_name: Option<String>,
    /// Exact title of one listed code action, to preview or apply it.
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<String>,
    /// Write the edit to Studio in one batch with digest checks and one undo step. Default
    /// false previews the edits.
    #[serde(skip_serializing_if = "Option::is_none")]
    apply: Option<bool>,
}

impl Harness {
    async fn lsp_call<T: Serialize + Send + 'static>(
        &self,
        tool: &'static str,
        input: T,
        failed: fn(&Value) -> bool,
    ) -> CallToolResult {
        let root = self.root.clone();
        native_call(move || {
            let mut args = serde_json::to_value(input)?;
            if tool == "diagnostics" {
                args["baseline_keys"] = serde_json::json!([lsp::session_key()]);
            }
            let result = lsp::query(&root, tool, args)?;
            let failed = failed(&result);
            reply::<LspReport>(result, failed)
        })
        .await
    }
}

#[tool_router(router = lsp_tools, vis = "pub(super)")]
impl Harness {
    /// Use after editing a script in Studio, or when a type error is reported, to see type
    /// errors and Luau lints for chosen scripts or the whole place. The place's luau-lsp server
    /// reads every script from the open Studio; requires resolve through the companion plugin's
    /// tree. Returns located diagnostics by instance path, each marked `new` against the session
    /// baseline when one is held, as a tool error when any is an error (with new_only, any new
    /// error).
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<LspReport>()
    )]
    async fn lsp_diagnostics(&self, Parameters(input): Parameters<Diagnostics>) -> CallToolResult {
        self.lsp_call("diagnostics", input, |r| {
            let key = if r["new_only"] == true { "new_errors" } else { "errors" };
            r[key].as_u64().unwrap_or(0) > 0
        })
        .await
    }

    /// Use to find where a function, type or table is declared across a place, to outline one
    /// script, or to get its foldable ranges. Kind workspace searches by name; document and
    /// folding need a script path. Returns symbols with name, kind, container and location; an
    /// outline pages with next_cursor. To find text use search_scripts.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<LspReport>()
    )]
    async fn lsp_symbols(&self, Parameters(input): Parameters<Symbols>) -> CallToolResult {
        self.lsp_call("symbols", input, |_| false).await
    }

    /// Use before changing a function or type, to follow it: definition, type definition,
    /// references, incoming or outgoing calls of a symbol given by name or position, or a
    /// script's require links. Returns locations by instance path with 1-based line, column and
    /// the line's text, and `at`, the name the call resolved to. A position off a name is an
    /// error that lists the names on its line.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<LspReport>()
    )]
    async fn lsp_navigate(&self, Parameters(input): Parameters<Navigate>) -> CallToolResult {
        self.lsp_call("navigate", input, |_| false).await
    }

    /// Use to read what the type checker knows at a name or position: hover types with doc
    /// comments, signature help, completions, inlay hints, Color3 values or semantic tokens.
    /// Returns the hover text, signatures, or rows by 1-based line and column.
    #[tool(
        annotations(
            read_only_hint = true,
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<LspReport>()
    )]
    async fn lsp_inspect(&self, Parameters(input): Parameters<Inspect>) -> CallToolResult {
        self.lsp_call("inspect", input, |_| false).await
    }

    /// Use to rename a symbol across scripts or to apply a code action, instead of editing each
    /// use by hand. Previews the edits by default; apply writes every touched script to Studio
    /// in one batch that refuses a script changed since the sync. Returns the edits by instance
    /// path and the write status.
    #[tool(
        annotations(
            read_only_hint = false,
            destructive_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        ),
        output_schema = schema_for_output::<LspReport>()
    )]
    async fn lsp_edit(&self, Parameters(input): Parameters<Edit>) -> CallToolResult {
        self.lsp_call("edit", input, |_| false).await
    }
}
