-- Only Instances are Roblox table keys, and weak keys cannot be Instances.
local lib = require("../stylelib")
local name = "WRIT51"
local VALUE_TYPES = {
	Axes = true, BrickColor = true, CFrame = true, Color3 = true, ColorSequence = true,
	ColorSequenceKeypoint = true, DateTime = true, Faces = true, Font = true, NumberRange = true,
	NumberSequence = true, NumberSequenceKeypoint = true, PhysicalProperties = true, Random = true,
	Ray = true, Rect = true, Region3 = true, Region3int16 = true, TweenInfo = true, UDim = true, UDim2 = true,
	Vector2 = true, Vector2int16 = true, Vector3 = true, Vector3int16 = true,
}

local function lint(ast, sourcepath, context)
	local bindings = lib.bindings(ast)
	local api = context.globals or {}
	local classes = { Instance = true, Player = true, Part = true, Model = true, Folder = true }
	for _, service in api.services or {} do
		classes[service] = true
	end
	for key in api.threadsafe or {} do
		local class = key:match("^([^:]+):")
		if class then
			classes[class] = true
		end
	end
	local function classify(annotation)
		if not annotation then
			return nil
		elseif annotation.tag == "reference" and not annotation.prefix then
			local kind = annotation.name.text
			return if classes[kind] then "instance" elseif VALUE_TYPES[kind] or kind == "EnumItem" then "value" else nil
		elseif annotation.tag == "group" then
			return classify(annotation.type)
		elseif annotation.tag == "union" then
			local kind
			for _, pair in annotation.types do
				local item = pair.node
				if item.tag ~= "optional" and not (item.tag == "reference" and item.name.text == "nil") then
					local member = classify(item)
					if not member or kind and kind ~= member then
						return nil
					end
					kind = member
				end
			end
			return kind
		end
		return nil
	end
	local function keyKind(node)
		local original = lib.unwrap(node)
		local decl = lib.binding(original)
		local kind = decl and classify(decl.annotation)
		if kind then
			return kind
		end
		local value = lib.resolve(original, bindings)
		if not value then
			return nil
		elseif value.tag == "call" then
			if lib.getService(value) then
				return "instance"
			end
			local head = value.func
			if head.tag == "indexname" and head.expression.tag == "global" then
				local class = head.expression.name.text
				return if class == "Instance" and head.index.text == "new" then "instance"
					elseif VALUE_TYPES[class] then "value" else nil
			end
		elseif lib.global(value, "script") or lib.global(value, "workspace") or lib.global(value, "game") then
			return "instance"
		elseif value.tag == "indexname" then
			local chain = lib.chainText(value)
			if chain and chain:match("^Enum%.[%w_]+%.[%w_]+$") then
				return "value"
			end
		end
		return nil
	end
	local weak, out = {}, {}
	local function field(tableNode, key)
		for _, entry in tableNode.entries do
			if entry.kind == "record" and entry.key.text == key
				or entry.kind == "general" and lib.stringValue(entry.key) == key then
				return entry.value
			end
		end
		return nil
	end
	local function report(key, weakKeys)
		local kind = keyKind(key)
		if kind == "value" or kind == "instance" and weakKeys then
			table.insert(out, lib.violation(name, key.location,
				if kind == "instance" then "Instance key in a weak table" else "Roblox value used as a table key",
				if kind == "instance" then "use a strong table or a stable key" else "use an Instance or a primitive key", sourcepath))
		end
	end
	lib.walk(ast, {
		visitExprCall = function(call)
			if lib.globalCall(call) ~= "setmetatable" or #call.arguments < 2 then
				return
			end
			local target = lib.resolve(call.arguments[1].node, bindings)
			local metadata = lib.resolve(call.arguments[2].node, bindings)
			if not target or not metadata or metadata.tag ~= "table" then
				return
			end
			local mode = lib.stringValue(lib.resolve(field(metadata, "__mode"), bindings))
			if mode and mode:find("k", 1, true) then
				weak[call], weak[target] = true, true
			end
		end,
	})
	lib.walk(ast, {
		visitExprTable = function(node)
			for _, entry in node.entries do
				if entry.kind == "general" then
					report(entry.key, weak[node])
				end
			end
		end,
		visitExprIndexExpr = function(node)
			local target = lib.resolve(node.expression, bindings)
			report(node.index, target and weak[target])
		end,
	})
	return out
end

return { name = name, lint = lint }
