# Luau hot paths

- Own and reset memory categories in shared threads. Use the [retention checks](engine-costs.md#runtime-workload) to investigate growth.
- Allocation is the usual cost, and native code does not cut it. Hoist tables out of loops and reuse them. Return several values instead of a temporary table. Keep numeric state in `Vector3` or plain numbers. Create no closure per item in a per-frame loop. `Vector3.new` does not allocate; `CFrame.new` and a closure that captures a loop variable do. (OPT18)
- Appending with `..=` in a loop copies the whole string each time, so build with `table.concat` or `buffer.writestring`. Build no strings per frame; precompute names and [keys](keys.md). (OPT27)
- Call string functions [through the library](../../rblx-writer/references/luau.md#language-behavior). `s:byte(i)` is about seven times slower than `string.byte(s, i)`, and native code does not help. (OPT27)
- Only `local function` and `local f = function` inline. Module-table functions, methods and recursive functions never do. Keep an inner-loop helper local, beside its loop. When two modules need it, its owner offers a batch function, so the call crosses modules once per batch.
- Run a batch in one thread, never one thread per item. Each `task.spawn` costs 280 ns or more. (OPT27)
- Give records one [shape](../../rblx-writer/references/style.md#owned-state). Keep `__index` functions and deep `__index` chains off hot objects.
- Keep `getfenv`, `setfenv` and `loadstring` out. They switch the optimizations off for the whole module, even on a read. (WRIT18)
- Choose between these by style, never for speed, because they measured equal: a builtin and its local alias; `ipairs`, `pairs` and generic iteration; `Magnitude` and squared distance; `table.insert` and `t[#t + 1]`; `math.sqrt` and `^ 0.5`; `math.floor` and `// 1`; a table filled with and without `table.create`, below about 1,000 elements. `pcall` adds about 7 ns, so never remove error handling for speed.
- In the tightest interpreted loops, `vector.magnitude` and `vector.dot` beat both distance forms, and `type(v) == "vector"` beats `typeof`.
- `--!optimize 2` inlines local functions and unrolls loops with constant bounds. Studio compiles at level 1; developers report that live games compile at level 2.

| Native code | Work |
|---|---|
| 3 to 15 times faster | Arithmetic, `bit32`, buffer access, vector math, numeric field writes |
| No gain | `buffer.readbits` and `writebits`, allocation, string work, method-form builtins, engine calls |

- Native code runs on servers and Android clients, and in Studio. Judge client code by its interpreted speed.
- Put `--!native` on the modules that do the arithmetic, or `@native` on one hot function. Each native function costs memory and startup time, and past the per-experience limit the rest runs interpreted. Annotate argument types, `Vector3` above all.
- Stay within 64K instructions in a block, 32K blocks in a function and one million instructions in a module. Remove breakpoints, which switch native off for their function. Confirm `<native>` frames in the Script Profiler, and read compiled sizes with `debug.dumpcodesize()` in the server Command Bar.

Use [runtime.md](../../rblx-writer/references/runtime.md) for profile/parallel scope checks and their limits.

Sources: [Luau optimization](https://luau.org/performance/), [Roblox native code generation](https://create.roblox.com/docs/luau/native-code-gen).
