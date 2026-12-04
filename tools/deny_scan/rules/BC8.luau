-- Use an explicit clock for elapsed time or a timestamp.
local syntax = require("../../style_assess/stylelib")
local lib = require("../lib")

local name = "BC8"

local function lint(ast, sourcepath, context)
	local out = {}
	local remedy = (context.options or {}).message or "use os.clock() for elapsed time or DateTime.now() for a timestamp"
	syntax.walk(ast, {
		visitExprCall = function(call)
			if syntax.globalCall(call) == "tick" then
				table.insert(out, lib.violation(name, call.location, "tick()", remedy, sourcepath))
			end
		end,
	})
	return out
end

return table.freeze({ name = name, lint = lint })
