local RunService = game:GetService("RunService")

RunService.Heartbeat:Connect(function()
	debug.profilebegin("Track.update.Sum")
	track.TimePosition = time
	if moving then track:AdjustSpeed(speed) end
	debug.profileend()
end)
RunService.PreSimulation:ConnectParallel(function()
	debug.profilebegin("Track.run.Sum")
	tracks.run:AdjustSpeed(speed)
	debug.profileend()
end)
function controller:step()
	debug.profilebegin("Track.step.Sum")
	other.TimePosition = time
	debug.profileend()
end
