-- Call parentheses and local non-member functions.
local lib = require("../stylelib")
local name = "WRIT42"

local function lint(ast, sourcepath)
	local out = {}
	lib.walk(ast, {
		visitExprCall = function(call)
			if not call.openParens then
				table.insert(out, lib.violation(name, call.location, "string or table call syntax",
					"put the argument in parentheses", sourcepath, "statements-and-calls"))
			end
		end,
		visitStatFunction = function(stat)
			if stat.name.tag == "global" then
				table.insert(out, lib.violation(name, stat.name.location, "global function declaration",
					"keep non-member functions local", sourcepath, "function-use-and-calls"))
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
