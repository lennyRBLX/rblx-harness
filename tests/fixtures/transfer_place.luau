-- Runs one `harness packages remove` call under Lute over a mock place, then prints the paths
-- still in the place. The Rust test replaces the CODE and BUSY markers.
local json = require("@std/json")

local function newInstance(class, name)
	local data = { Name = name, ClassName = class, attributes = {} }
	local children = {}
	local instance = {}
	function data.GetChildren()
		return table.clone(children)
	end
	function data.GetDescendants()
		local out = {}
		for _, child in children do
			table.insert(out, child)
			for _, below in child:GetDescendants() do
				table.insert(out, below)
			end
		end
		return out
	end
	function data.FindFirstChild(_, childName)
		for _, child in children do
			if child.Name == childName then
				return child
			end
		end
		return nil
	end
	function data.IsA(_, wanted)
		return wanted == class or (wanted == "LuaSourceContainer" and class == "ModuleScript")
	end
	function data.GetAttribute(_, key)
		return data.attributes[key]
	end
	function data.GetFullName()
		local parent = data.Parent
		return if parent then parent:GetFullName() .. "." .. name else name
	end
	return setmetatable(instance, {
		__index = data,
		__newindex = function(_, key, value)
			assert(key == "Parent", "only Parent changes")
			local old = data.Parent
			if old then
				local siblings = getmetatable(old).children
				table.remove(siblings, table.find(siblings, instance))
			end
			data.Parent = value
			if value then
				table.insert(getmetatable(value).children, instance)
			end
		end,
		children = children,
	})
end

local services = {}
for _, name in { "ReplicatedStorage", "ServerScriptService", "ServerStorage" } do
	services[name] = newInstance(name, name)
end
local function add(parent, class, name, attributes)
	local made = newInstance(class, name)
	for key, value in attributes or {} do
		made.attributes[key] = value
	end
	made.Parent = parent
	return made
end
local function tag(name)
	return { HarnessPackage = name, HarnessRevision = "1" }
end

local packages = add(services.ReplicatedStorage, "Folder", "Packages")
local index = add(packages, "Folder", "_Index", tag("_Index"))
add(add(index, "Folder", "jest@1"), "ModuleScript", "jest")
add(packages, "ModuleScript", "jest", tag("jest"))
add(packages, "ModuleScript", "JestGlobals", tag("JestGlobals"))
add(packages, "ModuleScript", "Shop")
add(packages, "ModuleScript", "Signal", tag("Signal"))
local tests = add(services.ServerScriptService, "Folder", "Tests")
for _, parent in { services.ReplicatedStorage, tests } do
	add(add(parent, "Folder", "TestSupport", tag("TestSupport")), "ModuleScript", "Codec")
end
local backup = add(services.ServerStorage, "Folder", "before", { HarnessBackup = true })
add(backup, "ModuleScript", "Signal", tag("Signal"))

local recordings = {}
services.HttpService = {
	JSONDecode = function(_, text)
		return json.deserialize(text)
	end,
	JSONEncode = function(_, value)
		return json.serialize(value)
	end,
}
services.RunService = {
	IsRunning = function()
		return false
	end,
}
services.ChangeHistoryService = {
	TryBeginRecording = function(_, name)
		-- A connector call already holds a recording, so Studio returns nil there.
		if BUSY then
			return nil
		end
		table.insert(recordings, "began " .. name)
		return "recording"
	end,
	FinishRecording = function(_, id, operation)
		assert(id == "recording", "finishes the recording it began")
		table.insert(recordings, operation)
	end,
}
local Enum = { FinishRecordingOperation = { Commit = "committed", Cancel = "cancelled" } }
local game = {}
function game.GetService(_, name)
	return services[name] or error(name .. " is not a service")
end

local function call()
--@CODE
end
print(call())
for _, name in { "ReplicatedStorage", "ServerScriptService", "ServerStorage" } do
	for _, instance in services[name]:GetDescendants() do
		print("LEFT|" .. instance:GetFullName())
	end
end
print("RECORDINGS|" .. table.concat(recordings, ","))
