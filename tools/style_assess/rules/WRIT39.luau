-- Operator spacing, continuation layout, and vertical alignment.
local lib = require("../stylelib")
local name = "WRIT39"

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local out = {}
	local function report(location, subject, remedy, reference)
		table.insert(out, lib.violation(name, location, subject, remedy, sourcepath, reference or "token-spacing"))
	end
	local function check(node)
		local op = node.operator
		local left, right = node.lhsOperand.location, node.rhsOperand.location
		local line, col = op.location.beginLine, op.location.beginColumn
		local after = op.location.endColumn
		local leftGap = left.endLine ~= line or source.lines[line]:sub(col - 1, col - 1):match("%s")
		local rightGap = right.beginLine ~= line or source.lines[line]:sub(after, after):match("%s")
		if not leftGap or not rightGap then
			report(op.location, "unspaced binary operator", "put a space on each side")
		end
		if left.endLine == line and right.beginLine > line then
			report(op.location, "operator ends the continued line", "put it at the start of the continuation", "expression-continuations")
		end
	end
	local tighter = {}
	lib.walk(ast, {
		visitExprBinary = function(node)
			for _, operand in { node.lhsOperand, node.rhsOperand } do
				if operand.tag == "binary" and (node.operator.text == "+" or node.operator.text == "-")
					and (operand.operator.text == "*" or operand.operator.text == "/" or operand.operator.text == "^") then
					tighter[operand] = true
				end
			end
		end,
	})
	lib.walk(ast, {
		visitExprBinary = function(node)
			if not tighter[node] then
				check(node)
			else
				local op = node.operator.location
				local line = source.lines[op.beginLine]
				if line:sub(op.beginColumn - 1, op.beginColumn - 1):match("%s")
					or line:sub(op.endColumn, op.endColumn):match("%s") then
					check(node)
				end
			end
		end,
	})
	for i, token in source.tokens do
		local previous = source.tokens[i - 1]
		local loc = token.location
		if previous and previous.location.endLine == loc.beginLine
			and source.lines[loc.beginLine]:sub(previous.location.endColumn, loc.beginColumn - 1):match("^[ \t][ \t]+$") then
			report(loc, "vertical alignment", "use a single space between tokens")
		end
	end
	return out
end

return { name = name, lint = lint }
