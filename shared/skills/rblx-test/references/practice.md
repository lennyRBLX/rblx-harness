# Roblox testing practice

### When to test

- Test a change that adds or alters behavior a player or caller can trigger, fixes a bug, or validates untrusted input. For a bug, write the test first and watch it fail.
- Skip type, syntax and compile errors, which `type_check`, Studio MCP output and lute cover. Skip formatting, engine behavior, data-only tables, forwarding, private helpers and covered paths.
- Stop when each changed action and each rejected input class has one passing test.

### What to test

- Test each user action once, end to end, and assert what a player or caller sees: state, Instances, replicated values and server results.
- Test each remote with valid payloads and with each class of invalid type, range, size and ownership.
- Test that leaving, respawning and closing release owned resources. Test authored algorithms at empty, single, limit and invalid input.

### Build a test

- Name specs `<Subject>.spec.luau`: feature specs under `tests/<Place>/<side>/`, package specs beside their package. Import each global from `JestGlobals`.
- Give each subject a `describe` and each action one `test`, named for the action and its result. Arrange with factory functions, act through the public entry point or the input signal the feature connects, then assert.
- Build fresh fixtures in each test and release them before it ends.
- Pre-test engine-free algorithms that need many trials in Lute, calling them in the owner's order with stand-ins for engine calls. Confirm in Studio; Jest specs stay the acceptance check.
- Mock only boundaries: remotes, DataStores, HTTP, time and randomness. Never mock the subject. Use `jest.mock` for modules, `jest.spyOn` for methods, `jest.globalEnv` for globals, and fake timers for time. Reset mocks with `clearMocks` or `resetMocks`.

### Jest in Luau

- Negate with `.never`. Use `toBe` for primitives and identity, `toEqual` for tables, `toThrow` for contract errors. Pass `jest.fn()`'s second return as the callback and assert on the first.
- In async or branching tests, call `expect.assertions(n)`. In async tests, return a promise or call `done` from `function(_, done)`, and set a timeout when slow.
- Use snapshots only for stable serialized output. Check `deviations.md` before using an API that JS Jest documents differently.

### Run and report

- Run affected specs through the [shared Jest driver](../../../../TOOLS.md#jest-driver) in stopped Edit, filtered with `testPathPattern` or `testNamePattern`. Run the full suite for broad changes or on request.
- Judge acceptance from source on a fresh run. `test_decode` reports a run `stale` when its recorded spec or subject digests differ from disk.
- Decode results with `test_decode`, then report them as [CORE.md](../../../CORE.md) directs.
