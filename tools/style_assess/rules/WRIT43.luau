-- Generalized iteration replaces legacy iterator helpers.
local lib = require("../stylelib")
local name = "WRIT43"

local function iterator(call)
	local head = lib.globalCall(call)
	return head == "pairs" or head == "ipairs"
end

local function lint(ast, sourcepath)
	local out = {}
	local function report(node)
		table.insert(out, lib.violation(name, node.location, "legacy iterator helper",
			"use generalized iteration over the collection; all three forms run at the same speed", sourcepath))
	end
	lib.walk(ast, {
		visitExprGlobal = function(node)
			if node.name.text == "pairs" or node.name.text == "ipairs" then
				report(node)
			end
		end,
		visitStatForIn = function(stat)
			if lib.global(lib.value(stat), "next") then
				report(lib.value(stat))
			end
		end,
	})
	return out
end

return { name = name, lint = lint, iterator = iterator }
