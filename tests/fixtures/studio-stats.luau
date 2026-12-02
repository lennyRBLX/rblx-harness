local json = require("@std/json")
local task = { wait = function(delay) assert(delay == 0.1) end }
local Enum = { DeveloperMemoryTag = { GetEnumItems = function()
	assert(isClient)
	return {{ Name = "LuaHeap" }}
end } }
local services = {
	Stats = {
		MemoryTrackingEnabled = isClient, InstanceCount = 15, PhysicsStepTime = 0.003,
		FrameTime = 0.018, RenderCPUFrameTime = 0.005, RenderGPUFrameTime = 0.004,
		HeartbeatTime = 0.011,
		GetTotalMemoryUsageMb = function() return 125 end,
		GetMemoryUsageMbForTag = function(_, tag)
			assert(isClient and tag.Name == "LuaHeap")
			return 7
		end,
	},
	RunService = {
		IsRunning = function() return true end,
		IsClient = function() return isClient end,
		IsServer = function() return not isClient end,
	},
	HttpService = { JSONEncode = function(_, capture) return json.serialize(capture) end },
}
local game = { PlaceId = 42, GetService = function(_, name) return assert(services[name]) end }
