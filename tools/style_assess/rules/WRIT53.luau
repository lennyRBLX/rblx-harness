-- Advisory: a constructor field is read by only one consumer path.
local lib = require("../stylelib")
local name = "WRIT53"

local function lint(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local module, literal = lib.module(ast, bindings)
	local functions = lib.functions(ast, bindings)
	local stack, reads, writes, out = {}, {}, {}, {}
	local function object(node)
		local decl = lib.binding(node)
		local fn = stack[#stack]
		if fn and fn.self == decl and functions[fn] and functions[fn].owner then
			return literal
		end
		local value = decl and lib.resolve(node, bindings)
		if value and value.tag == "call" then
			local constructor = lib.resolve(value.func, bindings)
			local statements = constructor and constructor.tag == "function" and constructor.body.statements
			local last = statements and statements[#statements]
			if last and last.tag == "return" and #last.expressions == 1 then
				value = lib.resolve(last.expressions[1].node, bindings)
			end
		end
		if value and value.tag == "table" then
			return value
		end
		return nil
	end
	local function record(node)
		local key = lib.member(node)
		local value = key and object(node.expression)
		if value and not writes[node] then
			reads[value] = reads[value] or {}
			reads[value][key] = reads[value][key] or {}
			reads[value][key][stack[#stack] or ast] = true
		end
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
				writes[pair.node] = true
			end
		end,
		visitStatFunction = function(stat)
			writes[stat.name] = true
		end,
		visitExprIndexName = record,
		visitExprIndexExpr = record,
	})
	for constructor, keys in reads do
		for _, entry in constructor.entries do
			if entry.kind == "record" then
				local key = entry.key.text
				local paths = keys[key]
				local first = paths and next(paths)
				local value = lib.resolve(entry.value, bindings)
				local public = literal == constructor and module and lib.pascal(key)
				if first and not next(paths, first) and not public and value and value.tag ~= "function" then
					table.insert(out, lib.violation(name, entry.key.location, "constructor field " .. key .. " has one read path",
						"check whether only that path should initialize the field", sourcepath))
				end
			end
		end
	end
	return out
end

return { name = name, lint = lint }
