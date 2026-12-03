-- Advisory: validate remote input before the handler uses it.
local lib = require("../stylelib")
local name = "WRIT59"

local signalParameters = { OnServerEvent = 2, OnClientEvent = 1 }
local invokeParameters = { OnServerInvoke = 2, OnClientInvoke = 1 }
local connections = { Connect = true, Once = true, ConnectParallel = true }
local factories = {
	array = true, children = true, enum = true, every = true, exactly = true,
	instance = true, instanceIsA = true, instanceOf = true, interface = true,
	intersection = true, intersectionList = true, keyOf = true, keys = true,
	literal = true, literalList = true, map = true, match = true,
	numberConstrained = true, numberConstrainedExclusive = true, numberMax = true,
	numberMaxExclusive = true, numberMin = true, numberMinExclusive = true, optional = true,
	set = true, some = true, strict = true, strictArray = true, strictInterface = true,
	tuple = true, type = true, typeof = true, union = true, unionList = true,
	valueOf = true, values = true, wrap = true,
}

local function requires(node, module)
	local argument = node and node.tag == "call" and node.arguments[1]
	return argument and lib.globalCall(node) == "require"
		and (lib.member(argument.node) or lib.stringValue(argument.node)) == module
end

local function tMember(node, bindings)
	node = lib.resolve(node, bindings)
	local member = lib.member(node)
	if member then
		local receiver = lib.resolve(node.expression, bindings)
		if lib.global(receiver, "t") or requires(receiver, "t") then
			return member
		end
	end
end

local function validator(node, bindings)
	node = lib.resolve(node, bindings)
	if node and node.tag == "call" then
		local factory = tMember(node.func, bindings)
		return factories[factory] and factory ~= "wrap"
	end
	local member = tMember(node, bindings)
	return member and not factories[member]
end

local function lint(ast, sourcepath)
	local bindings = lib.bindings(ast)
	local checked, out = {}, {}
	local function check(handler, firstPayload)
		handler = lib.resolve(handler, bindings)
		if not handler or handler.tag ~= "function" or checked[handler] == firstPayload then
			return
		end
		checked[handler] = firstPayload
		local payloads, validationReads, safe = {}, {}, {}
		for i = firstPayload, #handler.parameters do
			local decl = handler.parameters[i].node
			payloads[decl] = true
			safe[decl] = {}
		end

		local function checkArguments(call, apply)
			if call.tag == "call" and validator(call.func, bindings) then
				for _, argument in call.arguments do
					local node = lib.unwrap(argument.node)
					local decl = lib.binding(node)
					if payloads[decl] then
						apply(decl, node)
					end
				end
			end
		end

		local function validatedBy(node, truth, apply)
			node = lib.unwrap(node)
			if node.tag == "unary" and node.operator.text == "not" then
				validatedBy(node.operand, not truth, apply)
			elseif node.tag == "binary" and node.operator.text == (if truth then "and" else "or") then
				validatedBy(node.lhsOperand, truth, apply)
				validatedBy(node.rhsOperand, truth, apply)
			elseif truth then
				checkArguments(node, apply)
			end
		end

		local function allow(condition, truth, location, finish)
			validatedBy(condition, truth, function(decl)
				table.insert(safe[decl], {
					start = location,
					finish = { beginLine = finish.endLine, beginColumn = finish.endColumn },
				})
			end)
		end

		local function branches(node, consequent, alternative, finish)
			allow(node.condition, true, consequent.location, consequent.location)
			if alternative then
				local start = alternative.location or alternative.condition.location
				allow(node.condition, false, start, finish)
			end
		end

		lib.walk(handler.body, {
			visitExprCall = function(call)
				checkArguments(call, function(_, read)
					validationReads[read] = true
				end)
			end,
			visitExprBinary = function(node)
				local operator = node.operator.text
				if operator == "and" or operator == "or" then
					local rhs = node.rhsOperand.location
					allow(node.lhsOperand, operator == "and", rhs, rhs)
				end
			end,
			visitExprIfElse = function(node)
				branches(node, node.thenExpr, node.elseifs[1] or node.elseExpr, node.location)
				for i, branch in node.elseifs do
					branches(branch, branch.thenExpr, node.elseifs[i + 1] or node.elseExpr, node.location)
				end
			end,
			visitStatIf = function(stat)
				branches(stat, stat.thenBlock, stat.elseifs[1] or stat.elseBlock, stat.location)
				for i, branch in stat.elseifs do
					branches(branch, branch.thenBlock, stat.elseifs[i + 1] or stat.elseBlock, stat.location)
				end
			end,
			visitStatWhile = function(stat)
				allow(stat.condition, true, stat.body.location, stat.body.location)
			end,
			visitStatBlock = function(block)
				for i, stat in block.statements do
					local nextStat = block.statements[i + 1]
					if not nextStat then
						break
					elseif stat.tag == "expression" then
						local call = stat.expression
						if lib.globalCall(call) == "assert" and call.arguments[1] then
							allow(call.arguments[1].node, true, nextStat.location, block.location)
						elseif call.tag == "call" then
							local target = lib.resolve(call.func, bindings)
							if target and target.tag == "call" and tMember(target.func, bindings) == "strict" then
								allow(call, true, nextStat.location, block.location)
							end
						end
					elseif stat.tag == "conditional" and #stat.elseifs == 0 and not stat.elseBlock then
						local last = stat.thenBlock.statements[#stat.thenBlock.statements]
						if last and (last.tag == "return" or last.tag == "continue" or last.tag == "break"
							or last.tag == "expression" and lib.globalCall(last.expression) == "error") then
							allow(stat.condition, false, nextStat.location, block.location)
						end
					end
				end
			end,
		})

		for decl in payloads do
			local binding = bindings[decl]
			for _, read in binding.reads do
				local validated = validationReads[read]
				for _, range in safe[decl] do
					if not lib.before(read.location, range.start) and lib.before(read.location, range.finish) then
						local reassigned = false
						for _, write in binding.writes do
							reassigned = reassigned or (not lib.before(write.location, range.start)
								and lib.before(write.location, read.location))
						end
						if not reassigned then
							validated = true
							break
						end
					end
				end
				if not validated then
					table.insert(out, lib.violation(name, read.location, "remote payload " .. decl.name.text
						.. " used before a t check passes", "narrow the untrusted payload with t before using it", sourcepath))
					break
				end
			end
		end
	end

	lib.walk(ast, {
		visitExprCall = function(call)
			local method, head = lib.methodCall(call)
			local remote = head and lib.member(lib.resolve(head.expression, bindings))
			local firstPayload = remote and signalParameters[remote]
			if connections[method] and firstPayload and call.arguments[1] then
				check(call.arguments[1].node, firstPayload)
			elseif call.arguments[1] and requires(lib.resolve(call.func, bindings), "Event") then
				check(call.arguments[1].node, 2)
			end
		end,
		visitStatAssign = function(stat)
			for i, pair in stat.variables do
				local remote = lib.member(pair.node)
				if remote and invokeParameters[remote] then
					check(lib.value(stat, i), invokeParameters[remote])
				end
			end
		end,
	})
	return out
end

return { name = name, lint = lint }
