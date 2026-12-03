-- Columns count a tab as four spaces.
local lib = require("../stylelib")
local name = "WRIT38"

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local commentStarts = {}
	for _, comment in source.comments do
		local loc = comment.location
		for line = loc.beginLine, loc.endLine do
			commentStarts[line] = if line == loc.beginLine then loc.beginColumn else 1
		end
	end
	local out = {}
	for i, line in source.lines do
		line = line:gsub("\r$", "")
		local comment = commentStarts[i]
		local code = if comment then line:sub(1, comment - 1):gsub("[ \t]+$", "") else line
		if lib.columns(code) > 100 then
			table.insert(out, lib.violation(name, lib.at(i, 1), "code exceeds 100 columns", "wrap the code", sourcepath))
		end
		if comment then
			local prefix = line:match("^[ \t]*")
			local text = if comment == #prefix + 1 then line else prefix .. line:sub(comment)
			if lib.columns(text) > 80 then
				table.insert(out, lib.violation(name, lib.at(i, comment), "comment exceeds 80 columns", "wrap the comment", sourcepath))
			end
		end
	end
	return out
end

return { name = name, lint = lint }
