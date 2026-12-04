-- Constants use LOUD_SNAKE_CASE and are hoisted above other declarations.
local lib = require("../stylelib")
local name = "WRIT19"

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local groups, header, placement = lib.header(ast, bindings, source)
	local firstGroup = 1
	for _, stat in ast.statements do
		local group = groups[stat]
		if not header[stat] or group ~= 1 then
			firstGroup = stat.location.beginLine
			break
		end
		firstGroup = stat.location.endLine + 1
	end

	local out = {}
	for decl, entry in bindings do
		if entry.stat and entry.stat.tag == "local" and lib.constant(entry) then
			local remedy
			local dependent = header[entry.stat] and placement[entry.stat].dependent
			if not header[entry.stat] or decl.location.beginLine >= firstGroup and not dependent then
				remedy = "move the constant to the top of the file"
			elseif not lib.constantName(decl.name.text) then
				remedy = "name the constant in LOUD_SNAKE_CASE"
			end
			if remedy then
				table.insert(out, lib.violation(name, decl.location, decl.name.text, remedy, sourcepath))
			end
		end
	end
	return out
end

return { name = name, lint = lint }
