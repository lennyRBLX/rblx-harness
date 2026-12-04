-- WRIT29: pcall on a Yields/Throws member; xpcall + debug.traceback on a
-- runtime-resolved target; CanYield (WaitForChild) takes a timeout and a
-- nil-check, never a guard. Member sets come from api_dump through
-- context.globals and match by member name. A guarded member is skipped when
-- its receiver traces in-file to a required module's value: the module
-- itself, `<alias>.new(...)`, `<alias>(...)` or a field of `<alias>`, where
-- `<alias>` holds `require(...)`. A local traces through its declaration and
-- each plain assignment, an if expression through each branch, and any other
-- field through every non-nil assignment or table record of that field name.
-- Receivers from services, Instance.new, FindFirstChild*, WaitForChild,
-- parameters and unknown roots still match.
local syntax = require("@std/syntax")
local visitor = require("@std/syntax/visitor")
local lib = require("../stylelib")

local name = "WRIT29"

local function memberSet(map)
	local out = {}
	for key in map or {} do
		local member = key:match("[:.]([%w_]+)$")
		if member then
			out[member] = true
		end
	end
	return out
end

local function isRequire(node)
	return node ~= nil and node.tag == "call" and lib.globalCall(node) == "require"
end

-- every value assigned to each field name in the file, nil clears excluded
local function fieldValues(ast)
	local fields = {}
	local function add(key, value)
		value = lib.unwrap(value)
		if key == nil or value == nil or value.tag == "nil" then
			return
		end
		fields[key] = fields[key] or {}
		table.insert(fields[key], value)
	end
	lib.walk(ast, {
		visitStatAssign = function(stat)
			for i, pair in stat.variables do
				add(lib.member(pair.node), lib.value(stat, i))
			end
		end,
		visitExprTable = function(node)
			for _, entry in node.entries do
				if entry.kind == "record" then
					add(entry.key.text, entry.value)
				end
			end
		end,
	})
	return fields
end

-- whether every value a node can hold in the file passes test: a local
-- through its declaration and each plain assignment, an if expression
-- through each branch
local function traces(node, bindings, test, stack)
	node = lib.unwrap(node)
	if node == nil then
		return false
	end
	local decl = lib.binding(node)
	local values
	if decl then
		local entry = bindings[decl]
		if entry == nil or stack[decl] then
			return false
		end
		values = { entry.value }
		for _, stat in entry.writes do
			if stat.tag ~= "assign" then
				return false
			end
			for i, pair in stat.variables do
				if lib.binding(pair.node) == decl then
					table.insert(values, lib.value(stat, i) or false)
				end
			end
		end
	elseif node.thenExpr and node.elseExpr then
		values = { node.thenExpr, node.elseExpr }
		for _, branch in node.elseifs or {} do
			table.insert(values, branch.thenExpr)
		end
	else
		return test(node)
	end
	if #values == 0 then
		return false
	end
	if decl then
		stack[decl] = true
	end
	local all = true
	for _, value in values do
		if not value or not traces(value, bindings, test, stack) then
			all = false
			break
		end
	end
	if decl then
		stack[decl] = nil
	end
	return all
end

-- whether a receiver traces in-file to a value a required module made:
-- the module, `<alias>.new(...)`, `<alias>(...)`, a field of the module, or
-- a field whose every in-file assignment is one of these
local function requiredReceiver(bindings, fields)
	local fieldStack = {}
	local function isModule(node)
		return traces(node, bindings, isRequire, {})
	end
	local function made(node)
		if node.tag == "call" then
			if isRequire(node) then
				return true
			end
			local func = lib.unwrap(node.func)
			if func.tag == "indexname" and func.accessor.text == "." and func.index.text == "new" then
				return isModule(func.expression)
			end
			return lib.binding(func) ~= nil and isModule(func)
		elseif node.tag == "indexname" or node.tag == "index" then
			if isModule(node.expression) then
				return true
			end
			local key = lib.member(node)
			local values = key and fields[key]
			if values == nil or fieldStack[key] then
				return false
			end
			fieldStack[key] = true
			local all = true
			for _, value in values do
				if not traces(value, bindings, made, {}) then
					all = false
					break
				end
			end
			fieldStack[key] = nil
			return all
		end
		return false
	end
	return function(receiver)
		return traces(receiver, bindings, made, {})
	end
end

local function lint(ast, sourcepath, context)
	local globals = context.globals or {}
	if globals.yields == nil and globals.throws == nil then
		return {}
	end
	local guarded = memberSet(globals.yields)
	for member in memberSet(globals.throws) do
		guarded[member] = true
	end
	-- excepted members: a throw made impossible by another gate (WRIT25
	-- validates GetService names) or a nil-contract OPT12 already owns
	for _, member in (context.options or {}).except or {} do
		guarded[member] = nil
	end
	local canyield = memberSet(globals.canyield)

	local out = {}
	local pcallSpans = {}
	local fromRequire = requiredReceiver(lib.bindings(ast), fieldValues(ast))

	local v = visitor.create()
	v.visitExprCall = function(node)
		local gname = lib.globalCall(node)
		if gname == "pcall" or gname == "xpcall" then
			table.insert(pcallSpans, node.location)
		end
		return true
	end
	visitor.visitBlock(ast, v)

	local function wrapped(location)
		for _, span in pcallSpans do
			if syntax.span.subsumes(location, span) then
				return true
			end
		end
		return false
	end

	local v2 = visitor.create()
	v2.visitExprCall = function(node)
		local method, func = lib.methodCall(node)
		if method == nil then
			return true
		end
		if canyield[method] then
			-- CanYield takes a timeout and a nil-check, never a guard
			local args = lib.nodes(node.arguments)
			if #args < 2 then
				table.insert(
					out,
					lib.violation(name, node.location, method .. " without timeout", "pass a timeout and nil-check the result", sourcepath)
				)
			elseif wrapped(node.location) then
				table.insert(
					out,
					lib.violation(name, node.location, method .. " guarded", "CanYield takes a timeout and a nil-check, never a guard", sourcepath)
				)
			end
		elseif guarded[method]
			and not wrapped(node.location)
			and not fromRequire(func.expression) then
			table.insert(
				out,
				lib.violation(name, node.location, method, "pcall a Yields/Throws member", sourcepath)
			)
		end
		return true
	end
	visitor.visitBlock(ast, v2)
	return out
end

return table.freeze({ name = name, lint = lint })
