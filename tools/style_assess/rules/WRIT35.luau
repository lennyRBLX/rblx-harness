-- Requires use a static path in the header and bind the module by name.
local lib = require("../stylelib")
local name = "WRIT35"

local function pathInfo(node, bindings, seen)
	node = lib.unwrap(node)
	if not node then
		return false, 0
	elseif node.tag == "string" then
		local _, parents = node.token.text:gsub("%.%.%/", "")
		local leaf = node.token.text:match("([^/]+)$")
		return node.token.text:match("^[@./]") ~= nil, parents, leaf
	elseif lib.global(node, "script") then
		return true, 0
	elseif lib.getService(node) then
		return true, 0
	end
	local member = lib.member(node)
	if member then
		local static, parents = pathInfo(node.expression, bindings, seen)
		return static, parents + (if member == "Parent" then 1 else 0), member
	end
	if lib.methodCall(node) == "FindFirstAncestor" and lib.global(node.func.expression, "script") then
		local arg = node.arguments[1]
		return arg and lib.stringValue(arg.node) ~= nil, 0
	end
	local decl = lib.binding(node)
	local entry = decl and bindings[decl]
	if entry and #entry.writes == 0 and not seen[decl] then
		seen[decl] = true
		return pathInfo(entry.value, bindings, seen)
	end
	return false, 0
end

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local _, header = lib.header(ast, bindings, source)
	local declared, out = {}, {}
	for stat in header do
		for i, pair in stat.variables or {} do
			local node = lib.unwrap(lib.value(stat, i))
			if node then
				declared[node] = pair.node.name.text
			end
		end
	end
	local function report(node, subject, remedy)
		table.insert(out, lib.violation(name, node.location, subject, remedy, sourcepath))
	end
	lib.walk(ast, {
		visitExprCall = function(node)
			if lib.globalCall(node) ~= "require" then
				return
			end
			local arg = node.arguments[1]
			local static, parents, module = pathInfo(arg and arg.node, bindings, {})
			local binding = declared[node]
			if not static or #node.arguments ~= 1 then
				report(node, "dynamic require", "require a statically resolved module path")
			elseif parents > 1 then
				report(node, "require climbs more than one Parent", "root the path at a service or a common ancestor")
			elseif not binding then
				report(node, "require outside the header", "bind the dependency in the header")
			elseif module and module ~= "Parent" then
				module = module:gsub("%.luau?$", "")
				if module:match("^[%a_][%w_]*$") and binding ~= module then
					report(node, binding .. " requires " .. module, "name the binding after its module")
				end
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
