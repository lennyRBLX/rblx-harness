-- Fixed initialized bindings use const.
local lib = require("../stylelib")
local name = "WRIT58"

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local out, checked = {}, {}
	for _, entry in bindings do
		local stat = entry.stat
		if not stat or stat.tag ~= "local" or checked[stat] then
			continue
		end
		checked[stat] = true
		if not stat.equals or lib.raw(source, stat.localKeyword.location) ~= "local" then
			continue
		end
		local fixed = true
		for _, pair in stat.variables do
			fixed = fixed and #bindings[pair.node].writes == 0
		end
		if fixed then
			table.insert(out, lib.violation(name, stat.localKeyword.location, "fixed local binding",
				"declare the binding with const", sourcepath))
		end
	end
	return out
end

return { name = name, lint = lint }
