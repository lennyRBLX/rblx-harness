local function launch(part, other, force, position)
	part.Parent = container
	other.Parent = container
	part:ApplyImpulse(force)
	other:ApplyImpulseAtPosition(force, position)
	part.AssemblyLinearVelocity = force
end

projectile.Parent = container
task.defer(function()
	task.wait()
end)
projectile:ApplyImpulse(velocity)
