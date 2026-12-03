-- Trailing horizontal whitespace and a final newline.
local lib = require("../stylelib")
local name = "WRIT37"

local function changes(source)
	local trailing = {}
	for line, text in source.lines do
		local column = text:find("[ \t]+\r?$")
		if column and not source.verbatim[line] then
			trailing[line] = column
		end
	end
	local newline = source.text:find("\r?\n[ \t\r\n]*$")
	local extra
	if newline then
		local finish = newline + (if source.text:sub(newline, newline) == "\r" then 2 else 1)
		extra = if finish <= #source.text then finish else nil
	end
	return trailing, not newline, extra
end

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local trailing, newline, extra = changes(source)
	local out = {}
	for line, column in trailing do
		table.insert(out, lib.violation(name, lib.at(line, column), "trailing whitespace", "remove it", sourcepath))
	end
	if newline then
		local line = #source.lines
		table.insert(out, lib.violation(name, lib.at(line, #source.lines[line] + 1),
			"missing final newline", "end the file with a newline", sourcepath))
	elseif extra then
		local line = 1
		while source.offsets[line] < extra do
			line += 1
		end
		table.insert(out, lib.violation(name, lib.at(line, 1),
			"extra blank lines at end of file", "end the file with one newline", sourcepath))
	end
	return out
end

return { name = name, lint = lint, changes = changes }
