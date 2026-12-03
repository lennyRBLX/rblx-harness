-- Assertions use constant messages. Contract errors point to the caller.
local lib = require("../stylelib")
local name = "WRIT47"

local function constantString(node, bindings)
	node = lib.resolve(node, bindings)
	if not node then
		return false
	elseif node.tag == "string" then
		return true
	elseif node.tag == "interpolatedstring" then
		return #node.expressions == 0
	elseif node.tag == "binary" and node.operator.text == ".." then
		return constantString(node.lhsOperand, bindings) and constantString(node.rhsOperand, bindings)
	end
	return false
end

local function lint(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local out = {}
	lib.walk(ast, {
		visitExprCall = function(call)
			local head = lib.globalCall(call)
			local pair = call.arguments[2]
			if head == "assert" and not constantString(pair and pair.node, bindings) then
				table.insert(out, lib.violation(name, call.location,
					if pair then "assert message is not constant" else "assert has no message",
					"give assert a constant message and format dynamic messages in an error guard", sourcepath))
			elseif head == "error" then
				local level = lib.resolve(pair and pair.node, bindings)
				if not level or level.tag ~= "number" or tonumber(level.token.text) ~= 2 then
					table.insert(out, lib.violation(name, call.location, "error does not point to the caller",
						"use error(message, 2) for a caller contract failure", sourcepath))
				end
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
