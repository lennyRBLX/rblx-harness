# Luau

## Project tools

Call these tools on the project's `rblx_harness` MCP server. File paths are relative to the project root.

| Tool | Inputs and use |
|---|---|
| `find_function` | Supply one of `name`, `description`, or `line`. Add `path` to search one script, or `scope` (`packages`, `modules`, `types`, `services`, `controllers`) to search one region. A line lookup requires `path` and a 1-based line and returns the innermost function. A description ranks words in names, comments and bodies. `detail` returns `names`, `summaries`, `signatures` (default) or `source` (default for a line). |
| `find_type` | Use `path` to list a script's local and exported type aliases and type functions. Use `name` to search across scripts, optionally within a `scope`, or supply both to narrow the result. `detail` works as for `find_function`. |
| `write_boilerplate` | Supply a template `kind` and a bare `name`, such as `{"kind":"service","name":"Inventory"}`. Omit `place` for shared code. A service, controller, GUI or tool handler can target an existing place. Use the returned path. If the file already contains edits, inspect it before making changes. |
| `type_check` | Pass the affected `.luau` or `.lua` files in `paths`. When several place mappings exist, set `project` to the intended `.project.json` path. Follow each diagnostic to its reported line and column. Report `unavailable` as an unrun check. |

Both lookup tools return source ranges. To read the matched definition, pass its `path` and inclusive line bounds to `source_read` as `first` and `last`. To continue a search, send the same arguments with the returned `next_cursor` as `cursor`.

## Language behavior

- `const` prevents rebinding, not mutation. Freeze nested config where required; clone/freeze are shallow. Handle cycles in deep traversal.
- Narrow `unknown`; casts do not validate. Preserve generic type packs; use `()` for no returns. Read/write type properties do not enforce runtime access. Verify solver rollout for type functions, attributes and complex overloads; an RFC is insufficient. Primitive intersections do not create runtime ID brands.
- Preserve nil-bearing packs with `table.pack`, `.n`, `table.unpack(args, 1, args.n)`. Only a final call/vararg expands; parentheses truncate. Raw value varargs are not an iterator.
- Use `#` for dense arrays; count sparse tables explicitly and use `next(t) == nil` for dictionary emptiness. Remove backwards, or revisit swap-removed indices.
- Reserve `table.create(n, fillTable)` for shared references. Create a distinct table per slot when entries need independent state. Use `table.clear` to reset owned scratch tables and retain capacity when alias behavior allows it. Distinguish cached nil from a miss. Bound pools and reset reused state. Use stacks or loops for unbounded traversal.
- Use plain `string.find(..., 1, true)` for literals; escape external pattern input. Use format for precision, interpolation for substitution, `table.concat` for bulk.
- Distinguish bytes, codepoints and graphemes. Validate external UTF-8, handle `utf8.len` failure, and truncate UI text at grapheme boundaries.
- Use `os.clock` for elapsed time, epoch time for stored dates, `GetServerTimeNow` for shared timelines. Treat client timestamps as untrusted.
- Use `error(message, 2)` for caller contract failures. Protected-call errors are unknown values; traceback handlers must not yield.
- When passing a colon method to `pcall`, pass its receiver explicitly. Use protected calls when failures have defined handling or owned state must be released after failure. Do not wrap cleanup calls in `pcall` solely to discard errors.
- Reuse project Signal/Trove/Retry packages. Keep metatable/newproxy patterns out of owned game code (WRIT18).

Keep `const` when resolving syntax diagnostics. Apply TYPE3 pragma policy to owned source. Keep external examples' original pragmas unless their contract requires a change.

Sources: [syntax](https://luau.org/syntax/), [types](https://luau.org/typecheck/), [library](https://luau.org/library/), [compatibility](https://luau.org/compatibility/).
