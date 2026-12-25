# Luau source style

<a name="findings"></a>Clear a finding only by meeting its rule. Leave code that a false finding flags, and report the rule ID with the reason.

### Layout

- <a name="file-order"></a>Order a script: constants, services, requires, type requires, cyclic dependency `nil` locals, local types, `m`, `-- privates`, `-- publics`, `return m`. Put the longest line first in each group; a declaration that reads an earlier header binding goes after that binding and keeps its place. Every constant lives there, in `LOUD_SNAKE_CASE`. (WRIT19, WRIT34)
- <a name="services-and-requires"></a>In the header, get services with `GetService`, Workspace included, and require modules statically by absolute path, each bound to its own name. Climb at most one `Parent`. (WRIT25, WRIT35)
- <a name="module-table"></a>Name module tables `m` (WRIT1), laid out across lines: `__` private fields, public fields, then signals.
- <a name="section-comments"></a>Put local functions and lowerCamelCase methods under `-- privates`, PascalCase methods under `-- publics`. Use no other section comments. (WRIT36)

### Whitespace

- <a name="indent-and-line-limits"></a>Indent with tabs. Keep code under 100 columns and comments under 80, with no trailing spaces and one final newline. (WRIT37, WRIT38)
- <a name="token-spacing"></a>Space binary operators, except to show precedence, and space after commas. Skip vertical alignment. (WRIT15, WRIT39)
- <a name="blank-lines"></a>Keep each operation together: bindings with their guards, assertions, loops and returns, plus consecutive mutations. Separate operations, completed guards and functions with one blank line. Never put a blank line at a block's edge or stack two. (WRIT12)

### Statements

- <a name="statements-and-calls"></a>Write one statement per line, with no semicolons. Keep guards, simple calls, assertions, errors and multiple assignments on one line. Call with parentheses; leave block conditions bare. Quote strings with double quotes. (WRIT22, WRIT40, WRIT42)
- <a name="expression-continuations"></a>Break long expressions at logical units, starting each continued line with its operator, indented once. Put `then` alone after a long flat condition, and wrap grouped conditions as `if a and (` … `) then`.
- <a name="multiline-tables"></a>Give a multiline table its opening brace on the statement line, one entry per line and trailing commas. Put later call arguments after the closing brace. (WRIT14)
- <a name="value-choices"></a>Choose values with `if` expressions, and turn one longer than three lines into an `if` statement. Use `and`/`or` for short circuits and defaults, never `x and y or z`. (WRIT41)
- <a name="early-guards"></a>Return or continue early when the rest cannot apply, and join same-return guards with `elseif`. Guard only states that can occur. (WRIT52, WRIT54)
- Prefer `BodyForce` to `VectorForce` (WRIT31). Both give the same acceleration on the server. (Studio 0.750, 2026-12)

### Functions

- <a name="function-use-and-calls"></a>Create a function only for reuse, a public API, an owner operation or a callback; inline the rest, with their single-use argument tables. Keep non-member functions local. Use `:` for methods and `.` for constructors and plain functions. (WRIT20, WRIT55)
- <a name="parameters-and-returns"></a>Keep parameters few, with optional ones last. Return the same number of values from every branch. (WRIT45)
- <a name="types-and-untrusted-input"></a>Type public functions fully, and type locals only to add a contract. Type maps that miss keys as `{[K]: V?}`. Type untrusted input `unknown`, narrow it with `t`, and assert `typeof` nowhere else. (WRIT56, WRIT59)
- <a name="failures-and-assertions"></a>Return `ok, result` for expected failures. Throw only for caller contract failures, with `error(message, 2)`. Rethrow an error caught by `pcall` unchanged with `error(err, 0)`. Give `assert` a constant message, and format other messages with `if` and `error`. (WRIT47, WRIT64)

### State and data

- <a name="owned-state"></a>Give each record all its fields in one table literal, in one key order, so records share a shape. A singleton creates its owned tables when first needed. Copy shallowly, and mutate only owned state. (WRIT53)
- <a name="table-shapes-and-keys"></a>Keep each table list-like or dictionary-like, and iterate generically. Key Roblox values by Instance only, never in weak tables. (WRIT43, WRIT44, WRIT51)
- <a name="bindings-and-builtins"></a>Use `const` for fixed bindings and `local` for mutable ones. Call builtins directly. (WRIT49, WRIT58)
- <a name="unused-code"></a>Remove unused locals, parameters, assignments and commented-out code. (WRIT48, WRIT50)

### Naming and comments

- <a name="names"></a>Use PascalCase for public APIs, types and enums, and lowerCamelCase for locals and internal methods. Spell words out, and case acronyms as words except sets. Suffix yielding functions with `Async`. Name each module script after its module. (BC5, WRIT10, WRIT46)
- <a name="comments"></a>Comment why, in present tense, with `--`. Leave history, changelogs, authors and dates to Git. (WRIT57)
