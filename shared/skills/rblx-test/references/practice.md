# Roblox testing practice

### When to test

- Test a change that adds or alters behavior a player or caller can trigger, fixes a bug, or validates untrusted input. For a bug, write the test first.
- Skip type, syntax and compile errors, which `lsp_diagnostics`, `harness check studio` and Studio MCP output cover. Skip formatting, engine behavior, data-only tables, forwarding, private helpers and covered paths.
- Stop when each changed action and each rejected input class has one passing test.

### What to test

- Test each user action once, end to end, and assert what a player or caller sees: state, Instances, replicated values and server results.
- Test each remote with valid payloads and with each class of invalid type, range, size and ownership.
- Test that leaving, respawning and closing release owned resources. Test authored algorithms at empty, single, limit and invalid input.

### Oracles and marks

- Name each row's oracle and fixture where the row is defined: a recording, a case module or an acceptance line. A row with no oracle is `unrun`; say where one could come from.
- Run each new row before the build. It must fail for the reason it states; a pass or another failure is a test or design fault. Choose checks and sample points whose results differ between the candidates.
- Take each mark from the design line it tests. Keep it below the smallest real fault the row must catch and above the quantisation bound plus measured float error. State agreement and physics tolerances per check, from the scatter of repeat runs.
- Run the acceptance on unchanged code first and record each check's verdict. Judge a change only on checks that pass at baseline. A check whose verdict differs across runs is flaky; report it as k of n.
- Set limits before candidate runs. Ask before changing one, with the measured cause and the old and new values, then rerun.

### Replicated state and timing

- Compare replicated state at the same sequence key on each peer. Hash sets in sorted order. Send measured values as plain numbers through the real transport; a remote CFrame is lossy.
- <a name="timing"></a>State one-way timing with the measured clock offset between peers. Studio playtest timing is a loopback floor: back a live-network claim with emulated incoming lag or report it unrun. Time motion in physics steps with sample counts; a run below its minimum count is `unrun`.
- Inject faults at the sender behind a setting. Assert sent − injected = received. Run once at zero injection and assert nothing was injected.
- Stage each player as it joins; a short player count fails the row. Join late during change, at rest and after a second round of changes, and score the joiner field by field against a client that saw it live.
- Record each client's drawn fps and physics Hz per case with `context:case`, which marks a case `unrun` when its frame rate leaves the tolerance set before the run. Rerun those cases. To hold a client at a chosen frame rate, busy-wait in `PreRender`: 15 and 30 fps held while the server stayed at 60 Hz (Studio 0.751, 2026-12). Keep wake-up calls out of measured windows.

### Build a test

- Name spec modules `<Subject>.spec`: feature specs under the side's `Tests` folder in Studio, package specs beside their package. Import each global from `JestGlobals`.
- Give each subject a `describe` and each action one `test`, named for the action and its result. Arrange with factory functions, act through the public entry point or the input signal the feature connects, then assert.
- Studio test players have negative `UserId` values starting at −1. Call `Fire` on a `Scriptable` input binding to press an action. Scripted OS mouse moves never reach the game. (Studio 0.751, 2026-12)
- Build fresh fixtures in each test and release them before it ends.
- Use production assets and data; never swap or overwrite what the subject reads. Copy a baked or recorded fixture the tools cannot rebuild by transform, and check a zero-offset hash round trip.
- Size side-by-side lane gaps from collision bounds plus debris spread, assert zero cross-lane contact before scoring, and run at least two control lanes. A live test fails naming any fixture or enabled driver that shares its space.
- Leave global engine properties alone. A system that needs one [owns it](../../rblx-writer/references/runtime.md#contracts).
- Move fixture code that drivers share into `TestSupport`. A driver run a second time or named as acceptance stays as a disabled test that asserts against its reference.
- Pre-test engine-free algorithms that need many trials through `execute_luau` in stopped Edit, calling them in the owner's order with stand-ins for engine calls. First show the pre-test reproduces the current live result. Jest specs stay the acceptance check.
- Mock only boundaries: remotes, DataStores, HTTP, time and randomness. Never mock the subject. Use `jest.mock` for modules, `jest.spyOn` for methods, `jest.globalEnv` for globals, and fake timers for time. Reset mocks with `clearMocks` or `resetMocks`.

### Output

Follow the [logging rules](../../rblx-writer/references/logging.md) for console lines.

- On failure, state the check ID, observed, expected and limit, plus the worst reading's frame or time, the state around it and the run inputs. `context:series` and `context:sample` keep that reading for a quantity checked every frame.
- Build failure messages only on failure.
- Keep the first failure; count the rest.
- Put the cause in the result, so no one needs the console.
- Throw failures at level 0. The ID says where.
- Catch a traceback once, at the top. Let errors rise unwrapped below it.
- Report each failure once, on the side that found it.
- On pass, report one line.
- Return only what the caller decides on.
- Record raw product values. A mapping the test needs is a product fault.
- Store recorded data at the precision checks use. Keep the final hash and first mismatch, not one per frame.
- Tests check behavior and budgets; profilers measure frames.

### Jest in Luau

- Negate with `.never`. Use `toBe` for primitives and identity, `toBeCloseTo` for computed numbers, `toEqual` for tables, `toThrow` for contract errors. `toBe(0)` rejects `-0`, which zero times a negative number gives. Pass `jest.fn()`'s second return as the callback and assert on the first.
- In async or branching tests, call `expect.assertions(n)`. In async tests, return a promise or call `done` from `function(_, done)`, and set a timeout when slow.
- Use snapshots only for stable serialized output. Check `deviations.md` before using an API that JS Jest documents differently.

### Run and report

- Run affected specs through the [shared Jest driver](../../../../TOOLS.md#test-support) in stopped Edit, filtered with `testPathPattern` or `testNamePattern`. Pass `drafts = true` to run specs and the modules they require from unsaved editor text; the result says which text ran. Run the full suite for broad changes or on request.
- While iterating, run the target row and its direct controls. Before accepting, re-score every row and name any that got worse.
- Report a check over several conditions per condition. Score every recorded item, and show a watched subset as its own column.
- Judge acceptance from source on a fresh run. A decode reports a run `stale` when its recorded spec or subject digests differ from the scripts in the Studio it names. Rerun a stale result; never restore old source to make a run pass.
- Read the result `harness studio output` decodes, then report it as the [shared rules](../../../CORE.md#reporting) direct.
