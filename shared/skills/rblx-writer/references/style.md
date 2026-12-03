# Luau source style

### Layout

- Order a file: constants, services, requires, type requires, cyclic dependency `nil` locals, local types, `m`, `-- privates`, `-- publics`, `return m`. Order lines longest first within each group.
- Put every constant at the top as `LOUD_SNAKE_CASE`, even when one function uses it.
- Get services with `GetService` in the header only, Workspace included.
- Require modules statically by absolute path, named after the module. Climb at most one `Parent`.
- Name module tables `m` (WRIT1). Lay out a populated `m` across lines: private fields, public fields, then signals.
- Put local functions and lowerCamelCase methods under `-- privates`, PascalCase methods under `-- publics`. These are the only section comments.

### Whitespace

- Indent with tabs. Strip trailing spaces. End files with one newline.
- Keep lines under 100 columns and comments under 80.
- Keep each operation together: bindings with their guards, assertions, loops, returns, and consecutive mutations.
- Put one blank line between independent operations, after completed guards, and between functions. Never open or close a block with a blank line or stack blank lines.
- Space binary operators, except to show precedence. Space after commas. Skip vertical alignment.

### Statements

- Write one statement per line, with no semicolons. Keep guards, simple calls, assertions, errors and multiple assignments on one line.
- Break long expressions at logical units. Start each continued line with its operator, indented once. Put `then` on its own line after a long flat condition. Wrap grouped conditions as `if a and (` … `) then`.
- Keep a multiline table's opening brace on its statement line, one entry per line, with trailing commas. Put later call arguments after the closing brace.
- Choose values with `if` expressions. Use `and`/`or` for short circuits and defaults, never `x and y or z`. Turn an `if` expression over three lines into an `if` statement.
- Use `elseif` for guards with the same return.
- Leave block conditions unparenthesized. Call every function with parentheses.
- Return or continue early when the rest cannot apply. Guard only states that can occur, and trust invariants the owner keeps.
- Iterate with generalized iteration. Keep each table list-like or dictionary-like.

### Functions and API

- Create a function only for reuse, a public API, an owner operation, or a callback. Inline the rest, with their single-use argument tables.
- Use `:` for methods and `.` for constructors and plain functions. Keep non-member functions local.
- Keep parameters few, with optional ones last.
- Type public functions fully. Type locals only to add a contract. Type maps that miss keys as `{[K]: V?}`.
- Return the same number of values from every branch.
- Suffix yielding functions with `Async`.
- Return `ok, result` for expected failures. Throw only for caller contract failures, with `error(message, 2)`.
- Give `assert` a constant message. Format messages in an `if` with `error`.
- Assert `typeof` only on untrusted input; type that input `unknown` and narrow it.

### State and data

- Create owned tables when first needed. Give constructors only the fields every entry uses.
- Remove unused locals, parameters, assignments and commented-out code.
- Copy shallowly. Mutate only state the module owns.
- Call builtins directly instead of caching them in locals.
- Key Roblox values by Instance only, and never in weak tables.
- Use `const` for fixed bindings and `local` for mutable ones.

### Naming

- Use PascalCase for public APIs, types and enums; lowerCamelCase for locals and internal methods.
- Prefix private module fields with `__`.
- Spell words out. Case acronyms as words, except sets such as `XYZ`.
- Name each file after what it returns.

### Comments

- Explain why, in present tense. Leave out history, changelogs, authors and dates.
- Use `--` line comments.
