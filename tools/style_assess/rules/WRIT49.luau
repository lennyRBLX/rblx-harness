-- Advisory: call Luau and Roblox builtins directly. A local alias measured no faster.
local lib = require("../stylelib")
local name = "WRIT49"
local GLOBALS = {
	assert = true, collectgarbage = true, error = true, getfenv = true, getmetatable = true,
	ipairs = true, loadstring = true, newproxy = true, next = true, pairs = true, pcall = true,
	print = true, rawequal = true, rawget = true, rawlen = true, rawset = true, require = true,
	select = true, setfenv = true, setmetatable = true, tonumber = true, tostring = true,
	type = true, typeof = true, unpack = true, warn = true, xpcall = true,
}
local LIBRARIES = {
	bit32 = true, buffer = true, coroutine = true, debug = true, math = true, os = true,
	string = true, table = true, task = true, utf8 = true, vector = true, Instance = true,
	CFrame = true, Color3 = true, DateTime = true, UDim = true, UDim2 = true, Vector2 = true, Vector3 = true,
}
local VALUES = {
	huge = true, pi = true, maxinteger = true, mininteger = true, zero = true, one = true,
	identity = true, xAxis = true, yAxis = true, zAxis = true,
}

local function lint(ast, sourcepath)
	local out = {}
	local function check(decl, node)
		node = lib.unwrap(node)
		if not decl or not decl.name or not node then
			return
		end
		local member = lib.member(node)
		if node.tag == "global" and GLOBALS[node.name.text]
			or member and node.expression.tag == "global" and LIBRARIES[node.expression.name.text]
				and not VALUES[member] then
			table.insert(out, lib.violation(name, decl.location, "builtin cached in " .. decl.name.text,
				"call the builtin directly; the alias is no faster", sourcepath))
		end
	end
	lib.walk(ast, {
		visitStatLocalDeclaration = function(stat)
			for i, pair in stat.variables do
				check(pair.node, lib.value(stat, i))
			end
		end,
		visitStatAssign = function(stat)
			for i, pair in stat.variables do
				check(lib.binding(pair.node), lib.value(stat, i))
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
