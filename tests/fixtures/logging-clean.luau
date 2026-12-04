local RunService = game:GetService("RunService")
local Http = game:GetService("HttpService")
local count = 0
RunService.PreSimulation:Connect(function()
	count += 1
end)
print(string.format("frames %s", count))
local encoded = Http:JSONEncode({ count = count })

local function run()
	local ok, err = xpcall(work, debug.traceback)
	if not ok then
		warn(err)
	end
	local otherOk, otherErr = pcall(otherWork)
	assert(otherOk, otherErr)
end

local item = Instance.new("Part")
local row = { count = 1 }
print(row.count, item.Name)
local start = os.clock()
