-- shared helpers for the deny_scan lint rules. Rules read the CST, never raw
-- bytes — a denied name in a comment is token trivia and one in a string is a
-- CstExprConstantString value, and neither is a name node.
-- Path scoping matches instance paths, ClassName and RunContext (see ../rule_scope).
local scope = require("../rule_scope")
local syntax = require("../style_assess/stylelib")

local lib = {}

lib.scope = scope
lib.inPaths = scope.inPaths

type Block = typeof(require("@std/syntax").parse("").root)

-- Match inline and locally bound callbacks once per body, even across multiple connections.
-- With `repeated`, leave out Once callbacks, which run for a single frame.
function lib.phaseBodies(ast: Block, phases: { [string]: boolean }, repeated: boolean?): { [Block]: string }
	local bindings = syntax.bindings(ast)
	local bodies = {}
	syntax.walk(ast, {
		visitExprCall = function(call)
			local method, head = syntax.methodCall(call)
			local phase, argument
			if method == "Connect" or method == "ConnectParallel" or method == "Once" and not repeated then
				phase = syntax.member(syntax.resolve(head.expression, bindings))
				argument = call.arguments[1]
			elseif method == "BindToRenderStep" then
				phase = method
				argument = call.arguments[3]
			elseif method == "BindToSimulation" then
				phase = method
				argument = call.arguments[1]
			end
			if argument and phases[phase] then
				local fn = syntax.resolve(argument.node, bindings)
				if fn and fn.tag == "function" then bodies[fn.body] = phase end
			end
		end,
	})
	return bodies
end

-- The classes whose writes a rule treats apart from an unknown receiver's.
local CLASSES = { AnimationConstraint = true, Attachment = true, Bone = true, Camera = true }

-- The class an annotation names, or with `each` the class of the array elements it names.
local function annotated(annotation, each)
	if not annotation then return nil end
	if annotation.tag == "group" then return annotated(annotation.type, each) end
	if annotation.tag == "union" then
		local found = nil
		for _, pair in annotation.types do
			local item = pair.node
			if item.tag ~= "optional" and not (item.tag == "reference" and item.name.text == "nil") then
				local class = annotated(item, each)
				if not class or found and found ~= class then return nil end
				found = class
			end
		end
		return found
	end
	if each then
		return if annotation.tag == "array" then annotated(annotation.type) else nil
	end
	local name = annotation.tag == "reference" and not annotation.prefix and annotation.name.text
	return if CLASSES[name] then name else nil
end

local function classCall(node, method)
	local name = syntax.methodCall(node) == method and node.arguments[1] and syntax.stringValue(node.arguments[1].node)
	return if CLASSES[name] then name else nil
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

local function remember(known, node, class)
	local root, path = receiver(node)
	if not root then return end
	if path == "" then
		known[root] = if class then { [""] = class } else nil
	elseif class or known[root] and known[root][path] then
		local fields = table.clone(known[root] or {})
		fields[path] = class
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
		remember(known, node.func.expression, classCall(node, "IsA"))
	end
end

-- The class each assigned property's receiver is proven to be, keyed by the assigned node.
-- Proofs are annotations, casts, `{ Class }` arrays, IsA guards, FindFirstChildOfClass and
-- CurrentCamera. A target without a proof has no entry.
function lib.writtenClasses(ast: Block): { [any]: string }
	local out, scopes = {}, {}
	local positive, negative, after = {}, {}, {}
	-- Declaration -> path -> class. The path "[]" holds the class of the elements.
	local known = {}

	local function classOf(node, each)
		if not node then return nil end
		if node.tag == "group" then return classOf(node.expression, each) end
		if node.tag == "cast" then return annotated(node.annotation, each) end
		if node.tag == "index" and not each and not syntax.member(node) then
			return classOf(node.expression, true)
		end
		local root, path = receiver(node)
		local binding = syntax.binding(node)
		return binding and annotated(binding.annotation, each)
			or known[root] and known[root][if each then path .. "[]" else path]
			or not each and (classCall(node, "FindFirstChildOfClass")
				or syntax.member(node) == "CurrentCamera" and "Camera")
			or nil
	end

	local function check(target)
		out[target] = classOf(target.expression)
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
		visitStatForIn = function(stat)
			local list, item = stat.values[1].node, stat.variables[2]
			local iterator = syntax.globalCall(list)
			if (iterator == "ipairs" or iterator == "pairs") and list.arguments[1] then
				list = list.arguments[1].node
			end
			local class = item and classOf(list, true)
			if class then known[item.node] = { [""] = class } end
		end,
		visitStatLocalDeclaration = function(stat)
			for i, pair in stat.variables do
				local value = syntax.value(stat, i)
				local class, element = classOf(value), classOf(value, true)
				if class or element then known[pair.node] = { [""] = class, ["[]"] = element } end
			end
		end,
		visitStatAssign = function(stat)
			local values = {}
			for i, pair in stat.variables do
				check(pair.node)
				values[i] = classOf(syntax.value(stat, i))
			end
			for i, pair in stat.variables do
				-- A reassignment in a branch invalidates the proof after the branch.
				local root = receiver(pair.node)
				for _, scope in scopes do
					if scope[root] then remember(scope, pair.node, nil) end
				end
				remember(known, pair.node, values[i])
			end
		end,
		visitStatCompoundAssign = function(stat) check(stat.variable) end,
	})
	return out
end

function lib.inList(value, list)
	if list == nil then
		return false
	end
	for _, v in list do
		if v == value then
			return true
		end
	end
	return false
end

function lib.violation(name, location, subject, remedy, sourcepath)
	return {
		lintname = name,
		location = location,
		message = subject .. "|" .. remedy,
		severity = "warning",
		sourcepath = sourcepath,
	}
end

function lib.stringValue(node)
	-- token.text on a string constant is the CONTENT, quotes excluded —
	-- measured; a sub(2, -2) here chops real characters
	if node == nil or node.tag ~= "string" then
		return nil
	end
	return node.token.text
end

-- The value of a number constant with its sign, or nil for anything computed.
function lib.numberLiteral(node)
	if node == nil then
		return nil
	elseif node.tag == "number" then
		return tonumber((node.token.text:gsub("_", "")))
	elseif node.tag == "unary" and node.operator.text == "-" then
		local n = lib.numberLiteral(node.operand)
		return if n then -n else nil
	end
	return nil
end

return lib
