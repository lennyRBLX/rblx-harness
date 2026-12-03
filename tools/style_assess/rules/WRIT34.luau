-- Header group order and descending line length.
local lib = require("../stylelib")
local name = "WRIT34"

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local groups, header = lib.header(ast, lib.bindings(ast), source)
	local out, previous = {}, {}
	local highest = 0
	for _, stat in ast.statements do
		local group = groups[stat]
		if not group then
			continue
		end
		local loc = stat.location
		local line = source.lines[loc.beginLine]
		local finish = if loc.endLine == loc.beginLine then loc.endColumn - 1 else #line
		local width = lib.columns(line:sub(loc.beginColumn, finish):gsub("[ \t\r]+$", ""))
		if group < highest or group >= 5 and not header[stat] then
			table.insert(out, lib.violation(name, loc, "header group is out of order",
				"order constants, services, requires, type requires, cyclic dependencies, types, then m", sourcepath))
		elseif previous[group] and width > previous[group] then
			table.insert(out, lib.violation(name, loc, "longer declaration follows a shorter one",
				"order lines longest first within this header group", sourcepath))
		end
		previous[group] = width
		highest = math.max(highest, group)
	end
	return out
end

return { name = name, lint = lint }
