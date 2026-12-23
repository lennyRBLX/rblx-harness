-- Reject invalid AnimationConstraint writes and advise on joint update timing.
local syntax = require("../../style_assess/stylelib")
local lib = require("../lib")
local rule = require("../deny_table").BC10

local PHASES = {
	RenderStepped = true, PreRender = true, BindToRenderStep = true,
	PreAnimation = true, PostSimulation = true, Heartbeat = true,
}
local INVALID = { C0 = true, C1 = true, Part0 = true, Part1 = true }
local CLASS = "AnimationConstraint"

local function annotated(annotation)
	if not annotation then return false end
	if annotation.tag == "group" then return annotated(annotation.type) end
	if annotation.tag == "union" then
		local found = false
		for _, pair in annotation.types do
			local item = pair.node
			if item.tag ~= "optional" and not (item.tag == "reference" and item.name.text == "nil") then
				if not annotated(item) then return false end
				found = true
			end
		end
		return found
	end
	return annotation.tag == "reference" and not annotation.prefix and annotation.name.text == CLASS
end

local function classCall(node, method)
	return syntax.methodCall(node) == method and node.arguments[1]
		and syntax.stringValue(node.arguments[1].node) == CLASS
end

-- Keep field guards tied to the declaration at the root of the path.
local function receiver(node)
	node = syntax.unwrap(node)
	local member = syntax.member(node)
	if member then
		local root, path = receiver(node.expression)
		return root, path .. "." .. member
	end
	return syntax.binding(node) or (node.tag == "global" and node.name.text or nil), ""
end

local function remember(known, node, isJoint)
	local root, path = receiver(node)
	if not root then return end
	if path == "" then
		known[root] = if isJoint then { [""] = true } else nil
	elseif isJoint or known[root] and known[root][path] then
		local fields = table.clone(known[root] or {})
		fields[path] = isJoint or nil
		known[root] = fields
	end
end

local function narrow(condition, truth, known)
	local node = syntax.unwrap(condition)
	if node.tag == "unary" and node.operator.text == "not" then
		narrow(node.operand, not truth, known)
	elseif node.tag == "binary" and node.operator.text == (if truth then "and" else "or") then
		narrow(node.lhsOperand, truth, known)
		narrow(node.rhsOperand, truth, known)
	elseif truth and classCall(node, "IsA") then
		remember(known, node.func.expression, true)
	end
end

local function lint(ast, sourcepath, context)
	local out, scopes = {}, {}
	local positive, negative, after = {}, {}, {}
	local known = {}
	local remedy = context.options.message or rule.message

	local function constraint(node)
		if not node then return false end
		if node.tag == "group" then return constraint(node.expression) end
		if node.tag == "cast" then return annotated(node.annotation) end
		local root, path = receiver(node)
		local binding = syntax.binding(node)
		return (binding and annotated(binding.annotation)) or (known[root] and known[root][path])
			or classCall(node, "FindFirstChildOfClass")
	end

	local function check(target)
		local member = syntax.member(target)
		if INVALID[member] and constraint(target.expression) then
			local finding = lib.violation(rule.id, target.location, CLASS .. "." .. member, remedy, sourcepath)
			finding.severity = "error"
			table.insert(out, finding)
		end
	end

	syntax.walk(ast, {
		visitStatExpr = function(stat)
			local call = stat.expression
			if syntax.globalCall(call) == "assert" and call.arguments[1] then
				narrow(call.arguments[1].node, true, known)
			end
		end,
		visitStatWhile = function(stat) positive[stat.body] = stat.condition end,
		visitStatIf = function(stat)
			positive[stat.thenBlock] = stat.condition
			for _, branch in stat.elseifs do positive[branch.thenBlock] = branch.condition end
			if stat.elseBlock then
				negative[stat.elseBlock] = stat.condition
			elseif #stat.elseifs == 0 then
				local body = stat.thenBlock.statements
				local last = body[#body]
				if last and (last.tag == "return" or last.tag == "continue" or last.tag == "break"
					or last.tag == "expression" and syntax.globalCall(last.expression) == "error") then
					after[stat.thenBlock] = stat.condition
				end
			end
		end,
		visitStatBlock = function(block)
			table.insert(scopes, known)
			known = table.clone(known)
			if positive[block] then narrow(positive[block], true, known) end
			if negative[block] then narrow(negative[block], false, known) end
		end,
		visitStatBlockEnd = function(block)
			known = table.remove(scopes)
			if after[block] then narrow(after[block], false, known) end
		end,
		visitStatLocalDeclaration = function(stat)
			for i, pair in stat.variables do
				if constraint(syntax.value(stat, i)) then known[pair.node] = { [""] = true } end
			end
		end,
		visitStatAssign = function(stat)
			local values = {}
			for i, pair in stat.variables do
				check(pair.node)
				values[i] = constraint(syntax.value(stat, i))
			end
			for i, pair in stat.variables do
				-- A reassignment in a branch invalidates the proof after the branch.
				local root = receiver(pair.node)
				for _, scope in scopes do
					if scope[root] then remember(scope, pair.node, false) end
				end
				remember(known, pair.node, values[i])
			end
		end,
		visitStatCompoundAssign = function(stat) check(stat.variable) end,
	})

	for body, phase in lib.phaseBodies(ast, PHASES) do
		syntax.walk(body, {
			visitExprFunction = function() return false end,
			visitStatAssign = function(stat)
				for _, pair in stat.variables do
					if syntax.member(pair.node) == "Transform" then
						table.insert(out, lib.violation(rule.id, pair.node.location, "Transform in " .. phase,
							"For joints driven by an Animator, write Transform from BindToSimulation.", sourcepath))
					end
				end
			end,
		})
	end
	return out
end

return table.freeze({ name = rule.id, lint = lint })
