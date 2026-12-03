-- Advisory: inline helpers and argument tables with one direct use.
local lib = require("../stylelib")
local name = "WRIT55"

local function lint(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local functions, members = lib.functions(ast, bindings)
	local stack, directCalls, arguments, operations, out = {}, {}, {}, {}, {}
	local function ownerCall(call)
		local target = lib.resolve(call.func, bindings)
		local entry = functions[target]
		local method, head = lib.methodCall(call)
		local fn = stack[#stack]
		return entry and (entry.public or entry.owner)
			or method and fn and fn.self and lib.binding(head.expression) == fn.self and members[method]
	end
	lib.walk(ast, {
		visitExprFunction = function(fn)
			table.insert(stack, fn)
		end,
		visitExprFunctionEnd = function()
			table.remove(stack)
		end,
		visitStatAssign = function(stat)
			local fn = stack[#stack]
			if fn then
				for _, pair in stat.variables do
					local target = pair.node
					local receiver = target.expression
					local decl = lib.binding(receiver) or lib.binding(target)
					if decl and lib.before(decl.location, fn.location) then
						operations[fn] = true
					end
				end
			end
		end,
		visitExprCall = function(call)
			directCalls[call.func] = true
			if not ownerCall(call) then
				for _, pair in call.arguments do
					arguments[pair.node] = true
				end
			end
		end,
	})
	for decl, entry in bindings do
		if #entry.reads ~= 1 or #entry.writes ~= 0 or not entry.value then
			continue
		end
		local value = lib.unwrap(entry.value)
		local fn = functions[value]
		local subject
		if value.tag == "function" and fn and not fn.public and not fn.owner
			and not operations[value] and directCalls[entry.reads[1]] then
			subject = "local function has one direct call"
		elseif value.tag == "table" and arguments[entry.reads[1]] then
			local hasCallback = false
			for _, item in value.entries do
				local callback = lib.resolve(item.value, bindings)
				hasCallback = hasCallback or callback and callback.tag == "function"
			end
			if not hasCallback then
				subject = "argument table has one use"
			end
		end
		if subject then
			table.insert(out, lib.violation(name, decl.location, subject .. ": " .. decl.name.text,
				"consider inlining it at the call site", sourcepath))
		end
	end
	return out
end

return { name = name, lint = lint }
