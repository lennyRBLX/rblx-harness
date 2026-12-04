local RunService = game:GetService("RunService")
local Http = game:GetService("HttpService")
RunService.PreSimulation:Connect(function()
	print("frame")
	warn("frame")
	string.format("frame %s", 1)
	Http:JSONEncode("frame")
end)

local function run()
	local ok, err = xpcall(work, debug.traceback)
	release()
	assert(ok, err)
end

local item = Instance.new("Part")
local row = { count = 1 }
print(row)
warn(item)
local start = tick()
