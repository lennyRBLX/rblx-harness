-- Statement and table delimiters, plus one statement per line.
local lib = require("../stylelib")
local name = "WRIT40"

local function semicolons(source)
	local out, items = {}, table.clone(source.tokens)
	for _, comment in source.comments do
		table.insert(items, comment)
	end
	table.sort(items, function(a, b)
		return lib.before(a.location, b.location)
	end)
	local previousEnd = 1
	local function scanGap(finish)
		local gap = source.text:sub(previousEnd, finish - 1)
		local index = gap:find(";", 1, true)
		while index do
			local first = previousEnd + index - 1
			local line = 1
			while source.offsets[line + 1] <= first do
				line += 1
			end
			local column = first - source.offsets[line] + 1
			table.insert(out, { from = first, location = lib.at(line, column) })
			index = gap:find(";", index + 1, true)
		end
	end
	for _, item in items do
		local first, finish = lib.range(source, item.location)
		scanGap(first)
		if item.kind == "token" and lib.raw(source, item.location) == ";" then
			table.insert(out, { from = first, location = item.location, separator = true })
		end
		previousEnd = math.max(previousEnd, finish)
	end
	scanGap(#source.text + 1)
	return out
end

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local out = {}
	local function report(location, subject, remedy)
		table.insert(out, lib.violation(name, location, subject, remedy, sourcepath))
	end
	for _, item in semicolons(source) do
		report(item.location, "semicolon", "use a newline between statements or a comma between fields")
	end
	local guards = {}
	local function blockLayout(block)
		local previous
		for _, stat in block.statements do
			if previous and previous.location.endLine == stat.location.beginLine then
				report(stat.location, "several statements on one line", "put each statement on its own line")
			end
			previous = stat
		end
		if block ~= ast and block.location.beginLine == block.location.endLine
			and #block.statements == 1 and not guards[block] then
			report(block.statements[1].location, "inline block body", "put the body on its own line")
		end
	end
	lib.walk(ast, {
		visitStatBlock = blockLayout,
		visitStatIf = function(stat)
			if lib.guard(stat) then
				guards[stat.thenBlock] = true
				for _, branch in stat.elseifs do
					guards[branch.thenBlock] = true
				end
			end
		end,
	})
	return out
end

return { name = name, lint = lint, semicolons = semicolons }
