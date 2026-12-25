# Luau

## Project tools

Call these tools on the project's `rblx_harness` MCP server. Scripts are named by instance path joined with `/` from the service, such as `ServerScriptService/Services/Shop`.

| Tool | Inputs and use |
|---|---|
| `lsp_symbols` | Kind `workspace` with `query` finds functions, types and tables across a place by name; kind `document` with a script's instance `path` outlines its functions, types and top-level names, and the row whose line range holds a line names the function there. `all` adds locals and parameters; continue with `cursor`. |
| `search_scripts` | Find text across a place: 1–16 `queries`, optional `root`, `regex` and `context` lines. Hits carry path and line. Vendored code is skipped and counted. |
| `lsp_navigate` | Follow a symbol at an instance `path` by `name`, with a 1-based `line` or alone for its declaration, or by `line` and `column`: `definition`, `type_definition`, `references`, `incoming_calls`, `outgoing_calls`, or a script's require `links`. |
| `lsp_inspect` | Kind `hover` reads the inferred type and Moonwave doc comments at a `name` or position, which includes a module's header. |
| `write_boilerplate` | Supply a template `kind`, a bare `name` and the `studio_id`, such as `{"kind":"service","name":"Inventory","studio_id":"…"}`. Omit `place` for shared code. A service, controller, GUI or tool handler can target an existing place. A `module`, `server-script` or `client-script` takes an optional `parent` instance path. Use the returned instance path. If the script already holds edits, read it before changing it. |
| `lsp_edit` | Kind `rename` with `new_name`, or `code_actions` then one listed `action` title, at an instance `path`, `line` and `column`. It previews; `apply: true` writes every touched script in one Studio batch. |
| `lsp_diagnostics` | Pass the affected scripts' instance paths in `paths`, and `place` when the project has several. Follow each diagnostic to its reported line and column. Report `place-not-connected` as an unrun check. |

Read the lines a lookup returns with `read_script`. A closed place answers `place-not-connected`; open it in Studio and retry. Sibling scripts with the same name answer `ambiguous`; rename one. These tools read the text the script editor shows and list scripts with unsaved drafts under `drafts`. A script whose text is not UTF-8 is listed under `not_utf8` and stays out of results; fix its text in Studio.

<a name="renames"></a>Rename identifiers with `lsp_edit` kind `rename`. Use `multi_edit` `replace_all` only for dot-free text: with a `.` in `old_string` it can leave matches in the editor draft while reporting success, and the edit hook blocks when any remain.

## Language behavior

- `const` prevents rebinding, not mutation. Freeze nested config where required; clone/freeze are shallow. Handle cycles in deep traversal.
- Narrow `unknown`; casts do not validate. Preserve generic type packs; use `()` for no returns. Read/write type properties do not enforce runtime access. Verify solver rollout for type functions, attributes and complex overloads; an RFC is insufficient. Primitive intersections do not create runtime ID brands.
- Preserve nil-bearing packs with `table.pack`, `.n`, `table.unpack(args, 1, args.n)`. Only a final call/vararg expands; parentheses truncate. Raw value varargs are not an iterator.
- Use `#` for dense arrays; count sparse tables explicitly and use `next(t) == nil` for dictionary emptiness. Remove backwards, or revisit swap-removed indices.
- Reserve `table.create(n, fillTable)` for shared references. Create a distinct table per slot when entries need independent state. Use `table.clear` to reset owned scratch tables and retain capacity when alias behavior allows it. Distinguish cached nil from a miss. Bound pools and reset reused state. Use stacks or loops for unbounded traversal.
- Call string functions through the library, as `string.sub(s, i, j)`. Use plain `string.find(..., 1, true)` for literals; escape external pattern input. Use format for precision, interpolation for substitution, `table.concat` for text built in a loop. (OPT27)
- Distinguish bytes, codepoints and graphemes. Validate external UTF-8, handle `utf8.len` failure, and truncate UI text at grapheme boundaries.
- Use `os.clock` for elapsed time (BC8), epoch time for stored dates, `GetServerTimeNow` for shared timelines. Treat client timestamps as untrusted.
- Use `error(message, 2)` for caller contract failures. Protected-call errors are unknown values; traceback handlers must not yield.
- When passing a colon method to `pcall`, pass its receiver explicitly. Use protected calls when failures have defined handling or owned state must be released after failure. Do not wrap cleanup calls in `pcall` solely to discard errors.
- Reuse project Signal/Trove/Retry packages. Keep metatable/newproxy patterns out of owned game code (WRIT18).

Keep `const` when resolving syntax diagnostics. Apply TYPE3 pragma policy to owned source. Keep external examples' original pragmas unless their contract requires a change.

Sources: [syntax](https://luau.org/syntax/), [types](https://luau.org/typecheck/), [library](https://luau.org/library/), [compatibility](https://luau.org/compatibility/).
