-- Advisory: a guard rechecks a key the owner supplies.
local lib = require("../stylelib")
local name = "WRIT52"

local function lint(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local module, literal = lib.module(ast, bindings)
	local functions = lib.functions(ast, bindings)
	local stack, assigned, out = {}, {}, {}
	local function owner(node)
		local fn = stack[#stack]
		return fn and functions[fn] and functions[fn].owner and lib.binding(node) == fn.self
	end
	lib.walk(ast, {
		visitExprFunction = function(fn)
			table.insert(stack, fn)
		end,
		visitExprFunctionEnd = function()
			table.remove(stack)
		end,
		visitStatAssign = function(stat)
			for _, pair in stat.variables do
				local head = pair.node
				local key = lib.member(head)
				if key and (owner(head.expression) or module and lib.binding(head.expression) == module) then
					assigned[key] = true
				end
			end
		end,
	})
	local function guard(stat)
		if not lib.guard(stat) then
			return
		end
		local test = lib.unwrap(stat.condition)
		local value
		if test.tag == "unary" and test.operator.text == "not" then
			value = lib.unwrap(test.operand)
		elseif test.tag == "binary" and test.operator.text == "==" then
			if test.rhsOperand.tag == "nil" then
				value = lib.unwrap(test.lhsOperand)
			elseif test.lhsOperand.tag == "nil" then
				value = lib.unwrap(test.rhsOperand)
			end
		end
		local key = lib.member(value)
		if not key then
			return
		end
		local tableNode = if owner(value.expression) then literal else lib.resolve(value.expression, bindings)
		if not tableNode or tableNode.tag ~= "table" or assigned[key] then
			return
		end
		for _, entry in tableNode.entries do
			if entry.kind == "record" and entry.key.text == key then
				local initial = lib.resolve(entry.value, bindings)
				local known = initial and (lib.scalar(initial) or initial.tag == "table" or initial.tag == "function")
				if known and (initial.tag ~= "boolean" or initial.token.text ~= "false" or test.tag == "binary") then
					table.insert(out, lib.violation(name, test.location, "guard on owner-initialized key " .. key,
						"check whether the owner invariant makes this guard redundant", sourcepath))
				end
			end
		end
	end
	lib.walk(ast, {
		visitExprFunction = function(fn)
			table.insert(stack, fn)
		end,
		visitExprFunctionEnd = function()
			table.remove(stack)
		end,
		visitStatIf = guard,
	})
	return out
end

return { name = name, lint = lint }
