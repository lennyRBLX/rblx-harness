local rule = require("../rules/WRIT14")
local lib = require("../stylelib")

return function(ast, source)
	local edits = {}
	for _, issue in rule.changes(ast, source) do
		if issue.edit then
			table.insert(edits, issue.edit)
		end
	end
	-- Preserve padding for single-line constructors.
	lib.walk(ast, {
		visitExprTable = function(node)
			local open, close = node.openBrace.location, node.closeBrace.location
			if open.beginLine ~= close.beginLine then
				return
			end
			local _, first = lib.range(source, open)
			local finish = lib.range(source, close)
			local inner = source.text:sub(first, finish - 1)
			if #node.entries == 0 then
				if inner:match("^[ \t]+$") then
					table.insert(edits, { from = first, to = finish, text = "" })
				end
				return
			end
			local leading, trailing = inner:match("^[ \t]*"), inner:match("[ \t]*$")
			if leading ~= " " then
				table.insert(edits, { from = first, to = first + #leading, text = " " })
			end
			if trailing ~= " " then
				table.insert(edits, { from = finish - #trailing, to = finish, text = " " })
			end
		end,
	})
	return edits
end
