-- Advisory: a field of the singleton a module returns is read by only one consumer path. Records
-- are left alone: each holds every field in one literal, so they share a shape.
local lib = require("../stylelib")
local name = "WRIT53"

local function lint(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local module, literal = lib.module(ast, bindings)
	if not literal then
		return {}
	end
	local functions = lib.functions(ast, bindings)
	local stack, reads, writes, out = {}, {}, {}, {}
	local function singleton(node)
		local decl, fn = lib.binding(node), stack[#stack]
		return decl and (fn and fn.self == decl and functions[fn] and functions[fn].owner
			or lib.resolve(node, bindings) == literal)
	end
	local function record(node)
		local key = lib.member(node)
		if key and not writes[node] and singleton(node.expression) then
			reads[key] = reads[key] or {}
			reads[key][stack[#stack] or ast] = true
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
	for _, entry in literal.entries do
		if entry.kind == "record" then
			local key = entry.key.text
			local paths = reads[key]
			local first = paths and next(paths)
			local value = lib.resolve(entry.value, bindings)
			local public = module and lib.pascal(key)
			if first and not next(paths, first) and not public and value and value.tag ~= "function" then
				table.insert(out, lib.violation(name, entry.key.location, "singleton field " .. key .. " has one read path",
					"check whether only that path should initialize the field", sourcepath))
			end
		end
	end
	return out
end

return { name = name, lint = lint }
