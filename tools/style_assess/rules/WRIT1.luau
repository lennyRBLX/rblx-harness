-- Name exported module tables m and preserve method calling conventions.
local lib = require("../stylelib")
local name = "WRIT1"

local function lint(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local decl, module = lib.module(ast, bindings)
	local returned = lib.returned(ast)
	if not module then
		return {}
	end
	local out, methodNames = {}, {}
	local function report(location, subject, remedy, reference)
		table.insert(out, lib.violation(name, location, subject, remedy, sourcepath, reference or "module-table"))
	end
	if not decl or decl.name.text ~= "m" then
		report(returned.location, "exported module table", "name the module table m and return m")
	end
	if #module.entries > 0 and module.location.beginLine == module.location.endLine then
		report(module.location, "populated module table on one line", "lay out the module fields across lines")
	end
	local function member(node)
		if decl and lib.binding(node.expression) == decl then
			return lib.member(node)
		end
		return nil
	end
	local function explicitSelf(func)
		local first = func.parameters[1]
		return first and first.node.name.text == "self"
	end
	local previousKind = 1
	for _, entry in module.entries do
		if entry.kind == "record" then
			local key = entry.key.text
			local value = lib.resolve(entry.value, bindings)
			local kind = lib.fieldKind(key, value)
			if kind < previousKind then
				report(entry.location, key, "order module fields: __ private fields, public fields, then signals")
			end
			previousKind = math.max(previousKind, kind)
			if key ~= "new" and value and value.tag == "function" and explicitSelf(value) then
				methodNames[key] = true
				report(entry.location, key, "declare the method with :", "function-use-and-calls")
			end
		end
	end
	lib.walk(ast, {
		visitStatFunction = function(stat)
			local key = member(stat.name)
			if not key then
				return
			end
			local colon = stat.name.accessor.text == ":"
			if key == "new" and colon then
				report(stat.name.location, key, "declare constructors with .", "function-use-and-calls")
			elseif key ~= "new" and (colon or explicitSelf(stat.func)) then
				methodNames[key] = true
				if not colon then
					report(stat.name.location, key, "declare the method with :", "function-use-and-calls")
				end
			end
		end,
	})
	lib.walk(ast, {
		visitExprCall = function(call)
			local key = member(call.func)
			if key and methodNames[key] and not call.self then
				report(call.func.location, key, "call the method with :", "function-use-and-calls")
			elseif key == "new" and call.self then
				report(call.func.location, key, "call the constructor with .", "function-use-and-calls")
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
