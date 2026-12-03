-- Public signatures, optional parameters, and branch return arity.
local lib = require("../stylelib")
local name = "WRIT45"

local function returnPaths(block, report)
	for _, stat in block.statements do
		if stat.tag == "return" then
			local tail = stat.expressions[#stat.expressions]
			if not tail or tail.node.tag ~= "call" and tail.node.tag ~= "varargs" then
				report(#stat.expressions, stat.location)
			end
			return false
		elseif stat.tag == "conditional" then
			local falls = returnPaths(stat.thenBlock, report)
			for _, branch in stat.elseifs do
				local branchFalls = returnPaths(branch.thenBlock, report)
				falls = falls or branchFalls
			end
			local elseFalls = not stat.elseBlock or returnPaths(stat.elseBlock, report)
			if not falls and not elseFalls then
				return false
			end
		elseif stat.tag == "do" then
			if not returnPaths(stat.body, report) then
				return false
			end
		elseif stat.tag == "break" or stat.tag == "continue" then
			return true
		elseif stat.tag == "while" or stat.tag == "for" or stat.tag == "forin" or stat.tag == "repeat" then
			returnPaths(stat.body, report)
		elseif stat.tag == "expression" and lib.globalCall(stat.expression) == "error" then
			return false
		end
	end
	return true
end

local function lint(ast, sourcepath)
	local functions = lib.functions(ast, lib.bindings(ast))
	local out = {}
	local function report(location, subject, remedy, reference)
		table.insert(out, lib.violation(name, location, subject, remedy, sourcepath, reference or "parameters-and-returns"))
	end
	lib.walk(ast, {
		visitExprFunction = function(func)
			local entry = functions[func]
			local optional = false
			local untyped = not func.returnAnnotation or func.vararg and not func.varargAnnotation
			for _, pair in func.parameters do
				local param = pair.node
				untyped = untyped or not param.annotation
				if lib.optional(param.annotation) then
					optional = true
				elseif optional then
					report(param.location, "required parameter follows an optional one", "put optional parameters last")
				end
			end
			if entry and entry.public and untyped then
				report(entry.token and entry.token.location or func.location, "public function is missing types",
					"annotate every parameter and the return type", "types-and-untrusted-input")
			end
			local expected
			local function count(arity, location)
				if expected ~= nil and arity ~= expected then
					report(location, "inconsistent return arity", "return the same number of values on every path")
				end
				expected = expected or arity
			end
			if returnPaths(func.body, count) then
				count(0, func.endKeyword.location)
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
