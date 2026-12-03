-- Advisory: spec timing should be controlled by the test.
local lib = require("../stylelib")
local name = "WRIT62"

local function lint(ast, sourcepath)
	local out = {}
	if not lib.specSubject(sourcepath) then
		return out
	end
	local bindings = lib.bindings(ast)
	lib.walk(ast, {
		visitExprCall = function(call)
			local target = lib.resolve(call.func, bindings)
			if lib.global(target, "wait") or lib.member(target) == "wait"
				and lib.global(lib.resolve(target.expression, bindings), "task") then
				table.insert(out, lib.violation(name, call.location, "spec waits on real time",
					"use Jest fake timers or observe completion", sourcepath))
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
