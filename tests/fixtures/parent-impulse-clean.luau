local function launch(part, other, force)
	part:ApplyImpulse(force)
	part.Parent = container
	other:ApplyImpulse(force)
	if ready then
		part.AssemblyLinearVelocity = force
	end
	task.defer(function()
		part:ApplyImpulse(force)
	end)
	task.wait()
	part:ApplyImpulseAtPosition(force, position)

	part.Parent = container
	local elapsed = RunService.Heartbeat:Wait()
	part.AssemblyLinearVelocity = force * elapsed

	part.Parent = container
	part = other
	part:ApplyImpulse(force)

	part.Parent = container
	do
		part = replacement
	end
	part:ApplyImpulse(force)
end

local piece = first
piece.Parent = container
local piece = second
piece:ApplyImpulse(force)
