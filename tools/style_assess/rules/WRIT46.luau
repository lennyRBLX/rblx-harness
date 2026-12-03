-- Yielding functions carry an Async suffix.
local lib = require("../stylelib")
local name = "WRIT46"
local YIELDING = { wait = true, ["task.wait"] = true, ["coroutine.yield"] = true }
local METHODS = { WaitForChild = true }

local function lint(ast, sourcepath, context)
	local bindings = lib.bindings(ast)
	local functions, members = lib.functions(ast, bindings)
	local api = context.globals or {}
	local methods = table.clone(METHODS)
	local module = lib.module(ast, bindings)
	for method, yields in api.yields or {} do
		if yields then
			local key = method:match(":(%w+)$")
			if key then
				methods[key] = true
			end
		end
	end
	local stack, yielding, calls = {}, {}, {}
	lib.walk(ast, {
		visitExprFunction = function(node)
			table.insert(stack, node)
			calls[node] = {}
		end,
		visitExprFunctionEnd = function()
			table.remove(stack)
		end,
		visitExprCall = function(call)
			local fn = stack[#stack]
			if not fn then
				return
			end
			local target = lib.resolve(call.func, bindings)
			local method, head = lib.methodCall(call)
			if not (target and target.tag == "function") and method then
				local receiver = lib.binding(head.expression)
				if receiver and (receiver == fn.self or receiver == module) then
					target = members[method]
				end
			end
			if target and target.tag == "function" then
				calls[fn][target] = true
			elseif method and methods[method]
				or YIELDING[lib.globalCall(call)] or call.func.tag == "indexname"
					and call.func.expression.tag == "global" and YIELDING[lib.chainText(call.func)] then
				yielding[fn] = true
			end
		end,
	})
	local changed = true
	while changed do
		changed = false
		for fn, targets in calls do
			if not yielding[fn] then
				for target in targets do
					if yielding[target] then
						yielding[fn] = true
						changed = true
						break
					end
				end
			end
		end
	end
	local out = {}
	for fn in yielding do
		local entry = functions[fn]
		local token = entry and entry.token
		if token and not token.text:match("Async$") then
			table.insert(out, lib.violation(name, token.location, token.text .. " yields",
				"suffix the function name with Async", sourcepath))
		end
	end
	return out
end

return { name = name, lint = lint }
