-- Bind Roblox services through GetService in the header.
local lib = require("../stylelib")
local name = "WRIT25"

local function lint(ast, sourcepath, context)
	local source = lib.read(ast, sourcepath)
	local _, header = lib.header(ast, lib.bindings(ast), source)
	local known, allowed, out = { Workspace = true }, {}, {}
	local services = (context.globals or {}).services or {}
	for _, service in services do
		known[service] = true
	end
	for stat in header do
		for _, pair in stat.values or {} do
			allowed[lib.unwrap(pair.node)] = true
		end
	end
	local function report(node, subject, remedy)
		table.insert(out, lib.violation(name, node.location, subject, remedy, sourcepath))
	end
	local function checkIndex(node)
		local member = lib.member(node)
		if known[member] and lib.global(node.expression, "game") then
			report(node, "game service property", "bind " .. member .. " with game:GetService in the header")
		end
	end
	lib.walk(ast, {
		visitExprGlobal = function(node)
			if lib.global(node, "workspace") then
				report(node, "workspace global", 'bind Workspace with game:GetService("Workspace") in the header')
			end
		end,
		visitExprIndexName = checkIndex,
		visitExprIndexExpr = checkIndex,
		visitExprCall = function(node)
			if not lib.getService(node) then
				return
			end
			local pair = node.arguments[1]
			local service = pair and lib.stringValue(pair.node)
			if not allowed[node] then
				report(node, "GetService outside the header", "move the service binding to the header")
			elseif service and #services > 0 and not known[service] then
				report(pair.node, service, "use a service name from the API dump")
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
