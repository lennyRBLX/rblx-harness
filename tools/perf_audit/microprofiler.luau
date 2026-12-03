local visitor = require("@std/syntax/visitor")
local lib = require("../style_assess/stylelib")
local perframe = require("./perframe")

local profiler = {}

local NON_YIELDING_CALLBACKS = {
	["table.sort"] = 2,
	["string.gsub"] = 3,
	xpcall = 2,
}

local NON_YIELDING_METAMETHODS = {
	__index = true, __newindex = true, __iter = true, __len = true,
	__eq = true, __lt = true, __le = true, __tostring = true, __concat = true,
	__add = true, __sub = true, __mul = true, __div = true, __idiv = true,
	__mod = true, __pow = true, __unm = true,
}

local function argument(node, index)
	local pair = node.arguments[index]
	return pair and pair.node
end

function profiler.create(ast, report)
	local bindings = lib.bindings(ast)
	local contexts, parallelBodies = {}, {}
	for _, body in perframe.bodies(ast) do
		contexts[body] = "a per-frame body"
	end

	local function resolveFunction(node)
		local value = lib.resolve(node, bindings)
		return if value and value.tag == "function" then value else nil
	end

	local function addContext(node, context)
		local fn = resolveFunction(node)
		if fn and not contexts[fn.body] then
			contexts[fn.body] = context
		end
	end

	lib.walk(ast, {
		visitExprCall = function(node)
			local method = lib.methodCall(node)
			local target = lib.resolve(node.func, bindings)
			local head = lib.chainText(target)
			local restricted = head and NON_YIELDING_CALLBACKS[head]
			if method == "ConnectParallel" or method == "BindToMessageParallel" then
				local fn = resolveFunction(argument(node, if method == "ConnectParallel" then 1 else 2))
				if fn then parallelBodies[fn.body] = true end
			end
			if perframe.isEventConnection(node) then
				addContext(argument(node, 1), "a per-frame body")
			elseif method == "BindToRenderStep" then
				addContext(argument(node, 3), "a per-frame body")
			elseif method == "UpdateAsync" then
				addContext(argument(node, 2), "a non-yielding callback")
			elseif restricted then
				addContext(argument(node, restricted), "a non-yielding callback")
			end
		end,
		visitExprTable = function(node)
			for _, entry in node.entries do
				local key = if entry.kind == "record" then entry.key.text else lib.stringValue(entry.key)
				if NON_YIELDING_METAMETHODS[key] then
					addContext(entry.value, "a non-yielding metamethod")
				end
			end
		end,
		visitStatAssign = function(node)
			for index, pair in node.variables do
				if NON_YIELDING_METAMETHODS[lib.member(pair.node)] then
					addContext(lib.value(node, index), "a non-yielding metamethod")
				end
			end
		end,
		visitStatFunction = function(node)
			if NON_YIELDING_METAMETHODS[lib.member(node.name)] then
				addContext(node.func, "a non-yielding metamethod")
			end
		end,
	})

	local function isConstructor(node)
		if not node or node.tag ~= "call" or lib.member(node.func) ~= "new" then
			return false
		end
		local module = lib.resolve(node.func.expression, bindings)
		if not module then return false end
		if lib.globalCall(module) == "require" then
			local target = lib.resolve(argument(module, 1), bindings)
			while target and lib.globalCall(target) == "assert" do
				target = lib.resolve(argument(target, 1), bindings)
			end
			local path = lib.stringValue(target)
			if path then
				return path == "MicroProfiler" or path:match("[/%.]MicroProfiler$") ~= nil
			end
			local method = target and lib.methodCall(target)
			if method == "WaitForChild" or method == "FindFirstChild" then
				return lib.stringValue(argument(target, 1)) == "MicroProfiler"
			end
			module = target
		end
		return lib.global(module, "MicroProfiler") or lib.member(module) == "MicroProfiler"
	end

	local function client(node, state)
		node = lib.unwrap(node)
		local binding = lib.binding(node)
		return if binding then state.aliases[binding] elseif isConstructor(node) then node else nil
	end

	local function checkExit(node, state, before)
		for constructor in state.owned do
			if not before or not before.owned[constructor] then
				report(node, "MicroProfiler client can exit without Destroy", "destroy the client on each exit", "OPT24")
			end
		end
		for constructor in state.enabled do
			if not before or not before.enabled[constructor] then
				report(node, "MicroProfiler can remain enabled after capture", "call EnableProfiler(false) after the capture, including on error", "OPT26")
			end
		end
	end

	local function apply(operation, receiver, value, node, state, protected, certain)
		local owned = client(receiver, state)
		if operation == "CaptureAsync" then
			local restriction = state.captureContext or (state.parallel and "parallel execution")
			if restriction then
				report(node, "CaptureAsync in " .. restriction, "capture from a serial thread that may yield outside per-frame work", "OPT25")
			end
			if owned and state.owned[owned] then
				state.enabled[owned] = true
				if not protected then
					checkExit(node, state)
				end
			end
		elseif owned and certain then
			if operation == "Destroy" then
				state.owned[owned] = nil
			elseif operation == "EnableProfiler" and state.owned[owned]
				and value and value.tag == "boolean" then
				state.enabled[owned] = if value.value then true else nil
			end
		end
	end

	local function directCall(node, state, protected, certain)
		local member = lib.member(lib.resolve(node.func, bindings))
		if not member then return end
		local method, target = lib.methodCall(node)
		local receiver = if method then target.expression else argument(node, 1)
		local value = argument(node, if method then 1 else 2)
		apply(member, receiver, lib.unwrap(value), node, state, protected, certain)
	end

	local function call(node, state)
		if isConstructor(node) then
			state.owned[node] = true
			return
		end
		local name = lib.globalCall(node)
		local firstArgument = lib.unwrap(argument(node, 1))
		if name == "error" or name == "assert" and (not firstArgument or firstArgument.tag == "nil"
			or firstArgument.tag == "boolean" and not firstArgument.value) then
			checkExit(node, state)
		end
		if name == "pcall" or name == "xpcall" then
			local target = lib.resolve(argument(node, 1), bindings)
			local offset = if name == "pcall" then 2 else 3
			local member = lib.member(target)
			if member then
				apply(member, argument(node, offset), lib.unwrap(argument(node, offset + 1)), node, state, true, true)
			elseif target and target.tag == "function" then
				-- The caller owns cleanup for its captured clients. A single unconditional
				-- cleanup call in a protected callback also discharges that obligation.
				local stats = target.body.statements
				local only = #stats == 1 and stats[1]
				local direct = if only and only.tag == "expression" then only.expression
					elseif only and only.tag == "return" and #only.expressions == 1 then only.expressions[1].node
					else nil
				direct = lib.unwrap(direct)
				while direct do
					if direct.tag == "indexname" then
						direct = lib.unwrap(direct.expression)
					elseif lib.globalCall(direct) == "assert" then
						direct = lib.unwrap(argument(direct, 1))
					else
						break
					end
				end
				lib.walk(target.body, {
					visitExprFunction = function() return false end,
					visitExprCall = function(inner)
						directCall(inner, state, true, inner == direct)
					end,
				})
			end
			return
		end
		directCall(node, state, false, true)
	end

	local function assign(stat, state)
		local aliases = {}
		for index, pair in stat.variables do
			local binding = if stat.tag == "local" then pair.node else lib.binding(pair.node)
			if binding then
				table.insert(aliases, { binding = binding, client = client(lib.value(stat, index), state) })
			end
		end
		for _, entry in aliases do
			state.aliases[entry.binding] = entry.client
		end
	end

	return { contexts = contexts, parallelBodies = parallelBodies, checkExit = checkExit, call = call, assign = assign }
end

return profiler
