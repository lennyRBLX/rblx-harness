-- Use if expressions for short choices and leave block conditions unwrapped. An and/or
-- expression read only for its truth, such as a condition, is boolean logic, not a choice.
local lib = require("../stylelib")
local name = "WRIT41"

local function lint(ast, sourcepath)
	local out = {}
	local function report(node, subject, remedy, reference)
		table.insert(out, lib.violation(name, node.location, subject, remedy, sourcepath, reference or "value-choices"))
	end
	local truth = {}
	local function tested(node)
		node = lib.unwrap(node)
		if not node then
			return
		elseif node.tag == "binary" and (node.operator.text == "and" or node.operator.text == "or") then
			truth[node] = true
			tested(node.lhsOperand)
			tested(node.rhsOperand)
		elseif node.tag == "unary" and node.operator.text == "not" then
			tested(node.operand)
		end
	end
	local function condition(node)
		tested(node)
		if node.tag == "group" then
			report(node, "parenthesized block condition", "leave block conditions bare", "statements-and-calls")
		end
	end
	local function ifBranch(branch)
		local test = branch.condition
		condition(test)
		local node = lib.unwrap(test)
		if node.location.endLine > node.location.beginLine
			and node.tag == "binary" and (node.operator.text == "and" or node.operator.text == "or")
			and node.rhsOperand.tag ~= "group"
			and branch.thenKeyword.location.beginLine == test.location.endLine then
			report(branch.thenKeyword, "then shares a long flat condition's last line", "put then on its own line", "expression-continuations")
		end
	end
	lib.walk(ast, {
		visitStatIf = function(stat)
			ifBranch(stat)
			for _, branch in stat.elseifs do
				ifBranch(branch)
			end
		end,
		visitStatWhile = function(stat)
			condition(stat.condition)
		end,
		visitStatRepeat = function(stat)
			condition(stat.condition)
		end,
		visitExprIfElse = function(node)
			tested(node.condition)
			for _, branch in node.elseifs or {} do
				tested(branch.condition)
			end
			if node.location.endLine - node.location.beginLine >= 3 then
				report(node, "if expression over three lines", "use an if statement")
			end
		end,
		visitExprUnary = function(node)
			if node.operator.text == "not" then
				tested(node.operand)
			end
		end,
		visitExprBinary = function(node)
			local lhs = lib.unwrap(node.lhsOperand)
			if not truth[node] and node.operator.text == "or" and lhs.tag == "binary" and lhs.operator.text == "and" then
				report(node, "and/or value choice", "use an if expression")
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
