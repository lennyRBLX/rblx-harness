local lib = require("../stylelib")
local rule = require("../rules/WRIT43")

return function(ast, source)
	local edits = {}
	local bindings = lib.bindings(ast)
	local function compatible(call, arg)
		local value = lib.resolve(arg, bindings)
		if value and lib.globalCall(value) == "setmetatable" then
			return false
		end
		if value and value.tag == "table" and lib.globalCall(call) == "ipairs" then
			for _, entry in value.entries do
				if entry.kind ~= "list" or entry.value.tag == "nil" then
					return false
				end
			end
		end
		return true
	end
	lib.walk(ast, {
		visitStatForIn = function(stat)
			local call = lib.value(stat)
			if #stat.values ~= 1 or not rule.iterator(call) or #call.arguments ~= 1 then
				return
			end
			local arg = call.arguments[1].node
			if not compatible(call, arg) then
				return
			end
			local from, to = lib.range(source, call.location)
			local first, finish = lib.range(source, arg.location)
			-- Keep comments and preserve the single-value coercion on calls.
			if source.text:sub(from, first - 1):find("--", 1, true)
				or source.text:sub(finish, to - 1):find("--", 1, true) then
				return
			end
			local value = source.text:sub(first, finish - 1)
			if arg.tag == "call" or arg.tag == "varargs" then
				value = "(" .. value .. ")"
			end
			table.insert(edits, { from = from, to = to, text = value })
		end,
	})
	return edits
end
