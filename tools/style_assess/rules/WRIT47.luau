-- Assertions use constant messages. Contract errors point to the caller. A caught error
-- rethrown with level 0 keeps its original position.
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

-- Whether `node` reads, or passes to `tostring`, an error value a `pcall` or `xpcall`
-- declaration caught.
local function caughtError(node, bindings)
	node = lib.unwrap(node)
	if node and lib.globalCall(node) == "tostring" and #node.arguments == 1 then
		node = lib.unwrap(node.arguments[1].node)
	end
	local decl = lib.binding(node)
	local entry = decl and bindings[decl]
	local stat = entry and entry.stat
	if not stat or stat.tag ~= "local" or #entry.writes > 0 or #stat.values ~= 1 then
		return false
	end
	local head = lib.globalCall(lib.unwrap(stat.values[1].node))
	return (head == "pcall" or head == "xpcall") and stat.variables[1].node ~= decl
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
				local value = level and level.tag == "number" and tonumber(level.token.text)
				local message = call.arguments[1]
				if value == 0 and message and caughtError(message.node, bindings) then
					return
				end
				if value ~= 2 then
					table.insert(out, lib.violation(name, call.location, "error does not point to the caller",
						"use error(message, 2) for a caller contract failure", sourcepath))
				end
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
