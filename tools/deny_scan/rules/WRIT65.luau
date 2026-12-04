-- Log specific fields of known tables and Instances.
local syntax = require("../../style_assess/stylelib")
local lib = require("../lib")

local name = "WRIT65"
local INSTANCE_METHODS = {
	Clone = true, FindFirstChild = true, FindFirstChildOfClass = true, FindFirstChildWhichIsA = true,
	FindFirstAncestor = true, WaitForChild = true,
}
local TABLE_METHODS = { clone = true, create = true, freeze = true, pack = true }

local function lint(ast, sourcepath, context)
	local bindings = syntax.bindings(ast)
	local classes = { Instance = true, Player = true, Part = true, Model = true, Folder = true }
	local api = context.globals or {}
	for _, service in api.services or {} do classes[service] = true end
	for key in api.threadsafe or {} do
		local class = key:match("^([^:]+):")
		if class then classes[class] = true end
	end
	local remedy = (context.options or {}).message or "log the relevant fields or Instance name"

	local function classify(node)
		local original = syntax.unwrap(node)
		local binding = syntax.binding(original)
		local annotation = binding and binding.annotation
		if annotation and annotation.tag == "table" then
			return "table"
		elseif annotation and annotation.tag == "reference" and not annotation.prefix and classes[annotation.name.text] then
			return "Instance"
		end
		local value = syntax.resolve(original, bindings)
		if not value then return nil end
		if value.tag == "table" then
			return "table"
		elseif syntax.global(value, "game") or syntax.global(value, "workspace") or syntax.global(value, "script") then
			return "Instance"
		elseif value.tag == "indexname" and value.index.text == "Parent" and classify(value.expression) == "Instance" then
			return "Instance"
		elseif value.tag == "call" then
			local head = value.func
			local member = syntax.member(head)
			if syntax.getService(value) or member == "new" and syntax.global(head.expression, "Instance") then
				return "Instance"
			elseif member and TABLE_METHODS[member] and syntax.global(head.expression, "table") then
				return "table"
			elseif member and INSTANCE_METHODS[member] and classify(head.expression) == "Instance" then
				return "Instance"
			end
		end
		return nil
	end

	local out = {}
	syntax.walk(ast, {
		visitExprCall = function(call)
			local global = syntax.globalCall(call)
			if global ~= "print" and global ~= "warn" then return end
			for _, pair in call.arguments do
				local kind = classify(pair.node)
				if kind then
					table.insert(out, lib.violation(name, pair.node.location, global .. " of " .. kind, remedy, sourcepath))
				end
			end
		end,
	})
	return out
end

return table.freeze({ name = name, lint = lint })
