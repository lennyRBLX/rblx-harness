-- Blank lines at block boundaries and between operations.
local lib = require("../stylelib")
local name = "WRIT12"

local function changes(ast, source)
	local remove, insert = {}, {}
	local lines = source.lines
	local last = #lines - (if source.text:sub(-1) == "\n" then 1 else 0)
	local function blank(line)
		return line >= 1 and line <= last and lines[line]:match("^[ \t\r]*$") ~= nil
			and not source.protected[line]
	end
	while blank(last) do
		last -= 1
	end
	for line = 2, last do
		if blank(line - 1) and blank(line) then
			remove[line] = "stacked blank line"
		end
	end
	local function edge(from, step, limit)
		while from ~= limit and blank(from) do
			remove[from] = "blank line at the edge of a block"
			from += step
		end
	end
	local function functionDeclaration(stat)
		if stat.tag == "function" or stat.tag == "localfunction" then
			return true
		end
		for _, pair in stat.values or {} do
			if pair.node.tag == "function" then
				return true
			end
		end
		return false
	end
	lib.walk(ast, {
		visitExprTable = function(node)
			local start, finish = node.openBrace.location.beginLine, node.closeBrace.location.beginLine
			if start < finish then
				edge(start + 1, 1, finish)
				edge(finish - 1, -1, start)
			end
		end,
		visitStatBlock = function(block)
			if block ~= ast then
				local start, finish = block.location.beginLine, block.location.endLine
				if start < finish then
					edge(start + 1, 1, finish)
					edge(finish - 1, -1, start)
				end
			end
			for i, stat in block.statements do
				local following = block.statements[i + 1]
				local line = stat.location.endLine
				if not following or following.location.beginLine <= line then
					continue
				end
				local reason
				if functionDeclaration(stat) and functionDeclaration(following) then
					reason = "separate functions with a blank line"
				elseif lib.guard(stat) then
					reason = "add a blank line after the completed guard"
				end
				if reason then
					local gap = false
					for j = line + 1, following.location.beginLine - 1 do
						gap = gap or blank(j)
					end
					if not gap then
						insert[line] = reason
					end
				end
			end
		end,
	})
	return remove, insert
end

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local remove, insert = changes(ast, source)
	local out = {}
	for line, subject in remove do
		table.insert(out, lib.violation(name, lib.at(line, 1), subject, "remove the blank line", sourcepath))
	end
	for line, remedy in insert do
		table.insert(out, lib.violation(name, lib.at(line + 1, 1), "missing blank line", remedy, sourcepath))
	end
	return out
end

return { name = name, lint = lint, changes = changes }
