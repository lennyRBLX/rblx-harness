-- Multiline tables open on the statement line and use trailing commas.
local lib = require("../stylelib")
local name = "WRIT14"

local function changes(ast, source)
	local out = {}
	local function issue(location, subject, remedy, edit)
		table.insert(out, { location = location, subject = subject, remedy = remedy, edit = edit })
	end
	local listEntries = {}
	lib.walk(ast, {
		visitTableExprItem = function(entry)
			if entry.kind == "list" and entry.value.tag == "table" then
				listEntries[entry.value] = true
			end
		end,
		visitExprCall = function(node)
			for i, pair in node.arguments do
				local tableNode, following = pair.node, node.arguments[i + 1]
				if tableNode.tag == "table" and following
					and tableNode.openBrace.location.beginLine < tableNode.closeBrace.location.beginLine
					and following.node.location.beginLine > tableNode.closeBrace.location.endLine then
					issue(following.node.location, "argument on a separate line after a multiline table",
						"place the later argument after the closing brace on the same line")
				end
			end
		end,
		visitExprTable = function(node)
			local open, close = node.openBrace.location, node.closeBrace.location
			local multiline = open.beginLine ~= close.beginLine
			local last = node.entries[#node.entries]
			if multiline then
				if not listEntries[node] and source.lines[open.beginLine]:sub(1, open.beginColumn - 1):match("^[ \t]*$") then
					issue(open, "opening brace sits on its own line", "put the opening brace on the statement line")
				end
				local line = open.beginLine
				for _, entry in node.entries do
					if entry.location.beginLine <= line or entry.location.endLine == close.beginLine then
						issue(entry.location, "table entry shares a line", "give each entry its own line")
					end
					line = entry.location.endLine
				end
				if last and not last.separator then
					local _, finish = lib.range(source, last.value.location)
					issue(last.value.location, "missing trailing comma", "add a comma after the last entry",
						{ from = finish, to = finish, text = "," })
				end
			elseif last and last.separator and last.separator.text == "," then
				local first, finish = lib.range(source, last.separator.location)
				issue(last.separator.location, "single-line table has a trailing comma", "remove the trailing comma",
					{ from = first, to = finish, text = "" })
			end
		end,
	})
	return out
end

local function lint(ast, sourcepath)
	local out = {}
	for _, issue in changes(ast, lib.read(ast, sourcepath)) do
		table.insert(out, lib.violation(name, issue.location, issue.subject, issue.remedy, sourcepath))
	end
	return out
end

return { name = name, lint = lint, changes = changes }
