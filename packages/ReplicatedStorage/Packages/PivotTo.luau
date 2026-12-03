-- Model pivoting that moves characters by their root part.
local Players = game:GetService("Players")

-- Moves the model to the CFrame, optionally resting its bounding box on top of it.
return function(model: Model, matrix: CFrame, onTop: boolean?): ()
	onTop = not not onTop

	local root = model:FindFirstChild("HumanoidRootPart")
	local isCharacter = not not Players:GetPlayerFromCharacter(model)
	local pivot = isCharacter and root.CFrame or model:GetPivot()

	if onTop then
		local orientation, size = model:GetBoundingBox()
		matrix *= CFrame.new(0, (pivot.Y - orientation.Y) + size.Y / 2, 0)
	end

	if isCharacter then
		root.CFrame = matrix
		return
	end

	model:PivotTo(matrix)
end