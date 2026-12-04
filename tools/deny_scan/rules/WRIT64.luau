-- Report rethrows of a captured debug.traceback at the rethrow site.
local syntax = require("../../style_assess/stylelib")
local lib = require("../lib")

local name = "WRIT64"

local function capturesTraceback(value)
	if not value or syntax.globalCall(value) ~= "xpcall" then
		return false
	end
	local handler = value.arguments[2]
	local head = handler and syntax.unwrap(handler.node)
	return syntax.member(head) == "traceback" and syntax.global(head.expression, "debug")
end

local function lint(ast, sourcepath, context)
	local out = {}
	local bindings = syntax.bindings(ast)
	local blocks = {}
	local captured = {}
	local remedy = (context.options or {}).message or "let the original error propagate, or handle it without rethrowing its traceback"

	local function capture(stat)
		local values = stat.values
		local index = #values
		if not values[index] or not stat.variables[index + 1] or not capturesTraceback(values[index].node) then
			return
		end
		local success, failure = stat.variables[index].node, stat.variables[index + 1].node
		if stat.tag == "assign" then
			success, failure = syntax.binding(success), syntax.binding(failure)
		end
		if success and failure then
			captured[failure] = { success = success, stat = stat, block = blocks[#blocks] }
		end
	end

	local function unchanged(binding, site, stat)
		for _, write in bindings[binding].writes do
			if syntax.before(stat.location, write.location) and syntax.before(write.location, site) then
				return false
			end
		end
		return true
	end

	syntax.walk(ast, {
		visitStatBlock = function(block) table.insert(blocks, block) end,
		visitStatBlockEnd = function() table.remove(blocks) end,
		visitStatLocalDeclaration = capture,
		visitStatAssign = capture,
		visitExprCall = function(call)
			local global = syntax.globalCall(call)
			local first, second = call.arguments[1], call.arguments[2]
			if not first or (global ~= "assert" and global ~= "error") then return end
			local argument = if global == "assert" then second else first
			local failure = argument and syntax.binding(syntax.unwrap(argument.node))
			local origin = failure and captured[failure]
			local rethrow = global == "assert" and #call.arguments == 1 and capturesTraceback(first.node)
			if origin and table.find(blocks, origin.block) and unchanged(failure, call.location, origin.stat) then
				rethrow = global == "error" or syntax.binding(syntax.unwrap(first.node)) == origin.success
					and unchanged(origin.success, call.location, origin.stat)
			end
			if rethrow then
				table.insert(out, lib.violation(name, call.location, "rethrow of a captured traceback", remedy, sourcepath))
			end
		end,
	})
	return out
end

return table.freeze({ name = name, lint = lint })
