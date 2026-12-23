local RunService = game:GetService("RunService")

local function pose(joint: AnimationConstraint, child: Instance)
	joint.C0, joint.C1 = start, finish
	if child:IsA("AnimationConstraint") then
		child.Part0 = root
	end
	local found = root:FindFirstChildOfClass("AnimationConstraint")
	if found then
		found.Part1 = limb
	end
end

local function attach(candidate: Instance)
	if not candidate:IsA("AnimationConstraint") then return end
	candidate.Part1 = limb
end

local typed: AnimationConstraint = rig.Joint
typed.C0 = offset
local cast = rig.Other :: AnimationConstraint
cast.C1 = offset

RunService.RenderStepped:Connect(function()
	joint.Transform = offset
end)
RunService.PreRender:Connect(function()
	rig.Joint.Transform = offset
end)
local function draw()
	joint.Transform = offset
end
RunService:BindToRenderStep("Pose", 100, draw)
RunService.PreAnimation:Connect(function()
	joint.Transform = offset
end)
RunService.PostSimulation:Connect(function()
	if moving then joint.Transform = offset end
end)
RunService.Heartbeat:Connect(function()
	joint.Transform = offset
end)
