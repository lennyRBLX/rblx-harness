local lib = require("../stylelib")

return function(ast, source)
	local edits = {}
	for _, comment in source.comments do
		if comment.tag == "comment" and comment.text:match("^%-%- functions[ \t\r]*$")
			and lib.topLevelComment(ast, source, comment) then
			local first = lib.range(source, comment.location)
			table.insert(edits, { from = first + 3, to = first + 12, text = "publics" })
		end
	end
	return edits
end
