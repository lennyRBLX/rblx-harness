-- Prefer double quotes unless single quotes avoid escaping a double quote.
local lib = require("../stylelib")
local name = "WRIT22"

local function changes(ast, source)
	local out = {}
	lib.walk(ast, {
		visitExprConstantString = function(node)
			local raw = lib.raw(source, node.location)
			if node.quoteStyle == "single" and not raw:find('"', 1, true) then
				local from, to = lib.range(source, node.location)
				table.insert(out, { from = from, to = to, text = '"' .. raw:sub(2, -2) .. '"', location = node.location })
			end
		end,
	})
	return out
end

local function lint(ast, sourcepath)
	local out = {}
	for _, edit in changes(ast, lib.read(ast, sourcepath)) do
		table.insert(out, lib.violation(name, edit.location, "single-quoted string", "use double quotes", sourcepath))
	end
	return out
end

return { name = name, lint = lint, changes = changes }
