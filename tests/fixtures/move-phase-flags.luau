local RunService = game:GetService("RunService")

RunService.Heartbeat:Connect(function()
	if moving then
		humanoid:Move(direction)
	end
end)

local function steer()
	character.Humanoid:Move(direction, true)
end
RunService.Stepped:Connect(steer)

RunService.PostSimulation:ConnectParallel(function()
	controller:Move(direction)
end)
