-- Reads a module's leading header comment. Shared by the module_audit rules.
local header = {}

local function commentText(doc)
	local lines = {}
	for line in doc:gmatch("[^\n]+") do
		line = line:gsub("^%s*%-%-+%[?=*%[?", ""):gsub("%]=*%]%s*$", "")
		line = line:match("^%s*(.-)%s*$")
		if line ~= "" and not line:match("^[%-=*]+$") then
			table.insert(lines, line)
		end
	end
	return table.concat(lines, " ")
end

-- The header's text without comment markers, or nil when the module has none. Blank lines
-- and `--!` directives may precede it; a lone "Name:" label line opening it is skipped.
function header.text(source)
	local lines = {}
	for line in (source .. "\n"):gmatch("([^\n]*)\n") do
		table.insert(lines, line)
	end
	local i = 1
	while lines[i] and (lines[i]:match("^%s*$") or lines[i]:match("^%-%-!")) do
		i += 1
	end
	local text = {}
	local open = lines[i] and lines[i]:match("^%-%-%[(=*)%[")
	if open then
		local close = "]" .. open .. "]"
		while lines[i] do
			table.insert(text, lines[i])
			if lines[i]:find(close, 1, true) and (#text > 1 or lines[i]:find(close, 5, true)) then
				break
			end
			i += 1
		end
	else
		while lines[i] and lines[i]:match("^%s*%-%-") do
			table.insert(text, lines[i])
			i += 1
		end
	end
	local body = {}
	for n, line in text do
		if not (n <= 2 and commentText(line):match("^[%w_]+:$")) then
			table.insert(body, line)
		end
	end
	local joined = commentText(table.concat(body, "\n"))
	return if joined ~= "" then joined else nil
end

return header
