local lib = require("../stylelib")
local rule = require("../rules/WRIT37")

return function(_, source)
	local trailing, newline, extra = rule.changes(source)
	local edits = {}
	for line, column in trailing do
		local text = source.lines[line]:gsub("\r$", "")
		local from = lib.offset(source, line, column)
		if not extra or from < extra then
			table.insert(edits, {
				from = from,
				to = lib.offset(source, line, #text + 1),
				text = "",
			})
		end
	end
	if newline then
		local finish = #source.text + 1
		local ending = if source.text:sub(-1) == "\r" then "\n" else source.newline
		table.insert(edits, { from = finish, to = finish, text = ending })
	elseif extra then
		table.insert(edits, { from = extra, to = #source.text + 1, text = "" })
	end
	return edits
end
