local rule = require("../rules/WRIT12")

return function(ast, source)
	local edits = {}
	local remove, insert = rule.changes(ast, source)
	for line in remove do
		table.insert(edits, { from = source.offsets[line], to = math.min(source.offsets[line + 1], #source.text + 1), text = "" })
	end
	for line in insert do
		local offset = source.offsets[line + 1]
		table.insert(edits, { from = offset, to = offset, text = source.newline })
	end
	return edits
end
