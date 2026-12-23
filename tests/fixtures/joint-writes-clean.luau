local RunService = game:GetService("RunService")

local function pose(joint: Motor6D, child: Instance, mixed: Motor6D | AnimationConstraint)
	joint.C0, joint.C1 = start, finish
	if child:IsA("AnimationConstraint") then
		local child = joint
		child.Part0 = root
	else
		child.Part1 = limb
	end
	child.C0 = offset
	if not mixed:IsA("AnimationConstraint") then mixed.C1 = offset end
	local found = root:FindFirstChildOfClass("Motor6D")
	if found then found.Part1 = limb end
end

local current = rig:FindFirstChildOfClass("AnimationConstraint")
current = motor
current.C0 = offset

local selected = rig:FindFirstChildOfClass("AnimationConstraint")
if swap then selected = motor end
selected.C1 = offset
local model = rig
if model.Joint:IsA("AnimationConstraint") then
	local model = viewmodel
	model.Joint.C0 = offset
end

RunService.PreSimulation:Connect(function()
	anchored.Transform = offset
end)
RunService:BindToSimulation(function()
	joint.Transform = offset
end)
RunService.RenderStepped:Connect(function()
	viewmodel.C0 = offset
	local drawn = joint.Transform
	input.Changed:Connect(function()
		joint.Transform = drawn
	end)
end)
