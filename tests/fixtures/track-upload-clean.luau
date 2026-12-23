local RunService = game:GetService("RunService")

function controller:Start()
	track.TimePosition = time
	track:AdjustSpeed(speed)
	RunService.Heartbeat:Connect(function()
		debug.profilebegin("Track.update.Sum")
		track:AdjustWeight(weight)
		time = track.TimePosition
		input.Changed:Connect(function()
			track:AdjustSpeed(speed)
			track.TimePosition = time
		end)
		debug.profileend()
	end)
end
