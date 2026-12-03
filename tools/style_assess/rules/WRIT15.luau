-- Commas have no leading space and one trailing space on the same line.
local lib = require("../stylelib")
local name = "WRIT15"

local function changes(source)
	local edits = {}
	for i, token in source.tokens do
		if lib.raw(source, token.location) ~= "," then
			continue
		end
		local first, finish = lib.range(source, token.location)
		local previous, following = source.tokens[i - 1], source.tokens[i + 1]
		local from, to = first, finish
		local loc = token.location
		local line = source.lines[loc.beginLine]
		if previous and previous.location.endLine == loc.beginLine then
			local start = lib.offset(source, loc.beginLine, previous.location.endColumn)
			if source.text:sub(start, first - 1):match("^[ \t]+$") then
				from = start
			end
		end
		local tail = line:sub(loc.endColumn)
		local spaces = tail:match("^[ \t]*")
		local replacement = ","
		if tail:match("^[ \t]*%-%-") then
			replacement = ", "
			to += #spaces
		elseif following and following.location.beginLine == loc.endLine then
			local closing = following.text == "}" or following.text == ")" or following.text == "]"
			if not closing then
				replacement = ", "
			end
			to += #spaces
		end
		if source.text:sub(from, to - 1) ~= replacement then
			table.insert(edits, { from = from, to = to, text = replacement, location = loc })
		end
	end
	return edits
end

local function lint(ast, sourcepath)
	local out = {}
	for _, edit in changes(lib.read(ast, sourcepath)) do
		table.insert(out, lib.violation(name, edit.location, "comma spacing", "space after the comma, never before", sourcepath))
	end
	return out
end

return { name = name, lint = lint, changes = changes }
