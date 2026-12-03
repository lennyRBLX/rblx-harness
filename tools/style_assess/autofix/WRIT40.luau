local rule = require("../rules/WRIT40")
local lib = require("../stylelib")

return function(_, source)
	local edits, tokenIndex = {}, 1
	for _, item in rule.semicolons(source) do
		local line = source.lines[item.location.beginLine]
		local tail = line:sub(item.location.beginColumn + 1)
		while source.tokens[tokenIndex] and lib.range(source, source.tokens[tokenIndex].location) <= item.from do
			tokenIndex += 1
		end
		local following = source.tokens[tokenIndex]
		if item.separator then
			table.insert(edits, { from = item.from, to = item.from + 1, text = "," })
		elseif not following or following.text ~= "(" then
			local spaces = tail:match("^[ \t]*")
			local nextStatement = not tail:match("^%s*$") and not tail:match("^%s*%-%-")
			local replacement = if nextStatement then source.newline .. line:match("^[ \t]*") else ""
			table.insert(edits, { from = item.from, to = item.from + 1 + #spaces, text = replacement })
		end
	end
	return edits
end
