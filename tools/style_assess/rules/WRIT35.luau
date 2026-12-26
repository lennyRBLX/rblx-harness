-- Requires use a static path in the header and bind the module by name. A cyclic
-- dependency is a header `nil` local with a written type that Start assigns; without the
-- type the late require still raises type error 1024. When the module's name is taken, the
-- binding may join its parent's name and its own.
local syntax = require("@std/syntax")
local lib = require("../stylelib")
local name = "WRIT35"

local function pathInfo(node, bindings, seen)
	node = lib.unwrap(node)
	if not node then
		return false, 0
	elseif node.tag == "string" then
		local _, parents = node.token.text:gsub("%.%.%/", "")
		local folder, leaf = node.token.text:match("([^/]*)/?([^/]+)$")
		return node.token.text:match("^[@./]") ~= nil, parents, leaf, folder
	elseif lib.global(node, "script") then
		return true, 0
	elseif lib.getService(node) then
		return true, 0
	end
	local member = lib.member(node)
	if member then
		local static, parents, folder = pathInfo(node.expression, bindings, seen)
		return static, parents + (if member == "Parent" then 1 else 0), member, folder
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

-- The word and, when it ends in s, the word without it.
local function stems(word)
	if #word > 1 and word:sub(-1) == "s" then
		return { word, word:sub(1, -2) }
	end
	return { word }
end

-- Whether `binding` joins the module's name and its parent's name, in either order.
local function joined(binding, module, folder)
	if not folder or folder == "" or folder == "Parent" then
		return false
	end
	for _, a in stems(module) do
		for _, b in stems(folder) do
			if binding == a .. b or binding == b .. a then
				return true
			end
		end
	end
	return false
end

-- Spans of the bodies of functions named Start.
local function startBodies(ast)
	local spans = {}
	lib.walk(ast, {
		visitStatFunction = function(stat)
			if lib.member(stat.name) == "Start" then
				table.insert(spans, stat.func.location)
			end
		end,
		visitStatLocalFunction = function(stat)
			if stat.name.name.text == "Start" then
				table.insert(spans, stat.func.location)
			end
		end,
	})
	return spans
end

local function lint(ast, sourcepath)
	local source = lib.read(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local _, header = lib.header(ast, bindings, source)
	local declared, cyclic, names, out = {}, {}, {}, {}
	if typeof(sourcepath) == "table" and sourcepath.name then
		names[sourcepath.name] = true
	end
	for stat in header do
		for i, pair in stat.variables or {} do
			local node = lib.unwrap(lib.value(stat, i))
			names[pair.node.name.text] = true
			if node and node.tag ~= "nil" then
				declared[node] = pair.node.name.text
			elseif stat.tag == "local" then
				cyclic[pair.node] = pair.node.name.text
			end
		end
	end
	local starts = startBodies(ast)
	local function inStart(location)
		for _, span in starts do
			if syntax.span.subsumes(span, location) then
				return true
			end
		end
		return false
	end
	local function report(node, subject, remedy)
		table.insert(out, lib.violation(name, node.location, subject, remedy, sourcepath))
	end
	local untyped = {}
	lib.walk(ast, {
		visitStatAssign = function(stat)
			for i, pair in stat.variables do
				local decl = lib.binding(pair.node)
				local value = lib.unwrap(lib.value(stat, i))
				if decl and cyclic[decl] and value and inStart(stat.location) then
					declared[value] = cyclic[decl]
					if lib.globalCall(value) == "require" and not decl.annotation and not untyped[decl] then
						untyped[decl] = true
						report(decl, "untyped cyclic dependency " .. cyclic[decl], "give the local a written type, or type error 1024 stays")
					end
				end
			end
		end,
	})
	lib.walk(ast, {
		visitExprCall = function(node)
			if lib.globalCall(node) ~= "require" then
				return
			end
			local arg = node.arguments[1]
			local static, parents, module, folder = pathInfo(arg and arg.node, bindings, {})
			local binding = declared[node]
			if not static or #node.arguments ~= 1 then
				report(node, "dynamic require", "require a statically resolved module path")
			elseif parents > 1 then
				report(node, "require climbs more than one Parent", "root the path at a service or a common ancestor")
			elseif not binding then
				report(node, "require outside the header", "bind the dependency in the header")
			elseif module and module ~= "Parent" then
				module = module:gsub("%.luau?$", "")
				local clash = names[module] and joined(binding, module, folder)
				if module:match("^[%a_][%w_]*$") and binding ~= module and not clash then
					report(node, binding .. " requires " .. module, "name the binding after its module")
				end
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
