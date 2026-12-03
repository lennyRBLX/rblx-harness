-- Table literals use list entries or dictionary entries.
local lib = require("../stylelib")
local name = "WRIT44"

local function lint(ast, sourcepath)
	local out = {}
	lib.walk(ast, {
		visitExprTable = function(node)
			local list, dictionary = false, false
			for _, entry in node.entries do
				list = list or entry.kind == "list"
				dictionary = dictionary or entry.kind ~= "list"
			end
			if list and dictionary then
				table.insert(out, lib.violation(name, node.location, "mixed list and dictionary table",
					"split it into a list and a dictionary", sourcepath))
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
