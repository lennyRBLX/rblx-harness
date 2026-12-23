-- Delay impulses and velocity writes until the frame after parenting.
local visitor = require("@std/syntax/visitor")
local syntax = require("../../style_assess/stylelib")
local lib = require("../lib")
local rule = require("../deny_table").BC11

local function identifier(node)
	node = syntax.unwrap(node)
	return syntax.binding(node) or (node.tag == "global" and node.name.text or nil)
end

local function lint(ast, sourcepath, context)
	local out = {}
	local remedy = context.options.message or rule.message
	local yields = { Wait = true, WaitForChild = true }
	for api, canYield in context.globals.yields or {} do
		local method = api:match(":(%w+)$")
		if canYield and method then yields[method] = true end
	end

	local blocks, functions = {}, {}
	local frame = 0
	local function check(node, receiver, member)
		if blocks[#blocks][identifier(receiver)] == frame then
			table.insert(out, lib.violation(rule.id, node.location, member .. " after Parent", remedy, sourcepath))
		end
	end

	local v = visitor.create()
	v.visitStatBlock = function()
		table.insert(blocks, {})
		return true
	end
	v.visitStatBlockEnd = function()
		table.remove(blocks)
	end
	-- A wait in a nested function does not yield its caller.
	v.visitExprFunction = function()
		table.insert(functions, { blocks = blocks, frame = frame })
		blocks = {}
		return true
	end
	v.visitExprFunctionEnd = function()
		local outer = table.remove(functions)
		blocks, frame = outer.blocks, outer.frame
	end
	v.visitExprCall = function(call)
		local method, head = syntax.methodCall(call)
		local member = syntax.member(call.func)
		local impulse = method == "ApplyImpulse" or method == "ApplyImpulseAtPosition"
		local yield = yields[method] or syntax.globalCall(call) == "wait"
			or member == "wait" and syntax.global(call.func.expression, "task")
			or member == "yield" and syntax.global(call.func.expression, "coroutine")
		if not impulse and not yield then return true end
		visitor.visitExpression(call.func, v)
		for _, pair in call.arguments do visitor.visitExpression(pair.node, v) end
		if yield then
			frame += 1
		else
			check(call, head.expression, method)
		end
		return false
	end
	local function velocity(target)
		if syntax.member(target) == "AssemblyLinearVelocity" then
			check(target, target.expression, "AssemblyLinearVelocity")
		end
	end
	v.visitStatCompoundAssign = function(stat)
		visitor.visitExpression(stat.variable, v)
		visitor.visitExpression(stat.value, v)
		velocity(stat.variable)
		return false
	end
	v.visitStatAssign = function(stat)
		-- Evaluate all values before recording any of the writes in a parallel assignment.
		for _, pair in stat.variables do visitor.visitExpression(pair.node, v) end
		for _, pair in stat.values do visitor.visitExpression(pair.node, v) end
		for _, pair in stat.variables do velocity(pair.node) end
		for _, pair in stat.variables do
			local target = pair.node
			local id = identifier(target)
			if id then
				for _, block in blocks do block[id] = nil end
			elseif syntax.member(target) == "Parent" then
				local receiver = identifier(target.expression)
				if receiver then blocks[#blocks][receiver] = frame end
			end
		end
		return false
	end
	visitor.visitBlock(ast, v)
	return out
end

return table.freeze({ name = rule.id, lint = lint })
