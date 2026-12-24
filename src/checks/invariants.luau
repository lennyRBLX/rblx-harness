-- __HarnessInvariants: read-only state checks after a round. For each check it reports whether
-- the path resolves and, by kind, the instance's Enabled value, its descendant count, one
-- property's value, or how many instances below it carry a name.
local PLACE_SERVICES = {
	"Workspace", "Lighting", "MaterialService", "ReplicatedFirst", "ReplicatedStorage",
	"ServerScriptService", "ServerStorage", "StarterGui", "StarterPack", "StarterPlayer",
	"Teams", "SoundService", "Chat", "TextChatService", "LocalizationService", "TestService",
}
local SHOWN_PATHS = 5

-- The instance at a path, or at `settings/<Name>` the Studio settings object of that name.
local function locate(path: string): (Instance?, string?)
	local name = string.match(path, "^settings/([^/]+)$")
	if not name then
		return resolve(path)
	end
	local ok, object = pcall(function()
		return (settings() :: any)[name]
	end)
	if ok and object then
		return object, nil
	end
	return nil, "missing"
end

-- A property value as JSON holds it: an enum item as its name, an instance as its path, and any
-- other engine type as its text.
local function plain(value: any): any
	local kind = typeof(value)
	if kind == "EnumItem" then
		return value.Name
	elseif kind == "Instance" then
		return instancePath(value)
	elseif kind == "number" and (value ~= value or math.abs(value) == math.huge) then
		return tostring(value)
	elseif kind == "nil" or kind == "boolean" or kind == "number" or kind == "string" then
		return value
	end
	return tostring(value)
end

local function named(roots: { Instance }, name: string): (number, { string })
	local count, at = 0, {}
	for _, root in roots do
		for _, node in root:GetDescendants() do
			if node.Name == name then
				count += 1
				if count <= SHOWN_PATHS then
					table.insert(at, instancePath(node))
				end
			end
		end
	end
	return count, at
end

local rows = table.create(#Request.checks)
for index, item in Request.checks do
	local target, cause = nil, nil
	if item.path then
		target, cause = locate(item.path)
	end
	local row: any = { found = cause or "present" }
	if target and item.kind == "enabled" then
		local ok, value = pcall(function()
			return (target :: any).Enabled
		end)
		if ok and type(value) == "boolean" then
			row.value = value
		end
	elseif target and item.kind == "count" then
		local total = 0
		for _, node in target:GetDescendants() do
			if item.class == nil or node:IsA(item.class) then
				total += 1
			end
		end
		row.value = total
	elseif target and item.kind == "property" then
		local ok, value = pcall(function()
			return plain((target :: any)[item.property])
		end)
		if ok then
			row.value = value
		else
			row.error = tostring(value)
		end
	elseif item.kind == "absent_name" and not cause then
		local roots = { target }
		if not target then
			for _, name in PLACE_SERVICES do
				table.insert(roots, game:FindFirstChildOfClass(name))
			end
		end
		row.value, row.at = named(roots, item.name)
	end
	rows[index] = row
end
return reply(HttpService:JSONEncode({ rows = rows }))
