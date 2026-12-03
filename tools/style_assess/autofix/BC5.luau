return function(_, source)
	local edits, width = {}, math.huge
	for i, line in source.lines do
		local indent = line:match("^([ \t]+)%S")
		if not source.protected[i] and indent then
			local _, spaces = indent:gsub(" ", "")
			if spaces > 0 then
				width = math.min(width, spaces)
				table.insert(edits, { line = i, spaces = spaces, tabs = #indent - spaces })
			end
		end
	end
	local unit = if width == 2 then 2 else 4
	for _, edit in edits do
		edit.from = source.offsets[edit.line]
		edit.to = edit.from + edit.spaces + edit.tabs
		edit.text = string.rep("\t", edit.tabs + math.ceil(edit.spaces / unit))
	end
	return edits
end
