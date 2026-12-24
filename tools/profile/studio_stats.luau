local function sampleStats(dataModel: DataModel, side: string, count: number, intervalMs: number)
	local stats = dataModel:GetService("Stats")
	local run = dataModel:GetService("RunService")
	assert(run:IsRunning(), "Select a running playtest")
	assert(if side == "CLIENT" then run:IsClient() else run:IsServer(), "Unexpected playtest side")
	local tracking = stats.MemoryTrackingEnabled
	local tags = if tracking then Enum.DeveloperMemoryTag:GetEnumItems() else {}
	local samples = {}
	local start = os.clock()
	for i = 1, count do
		if i > 1 then task.wait(intervalMs / 1000) end
		local row = {
			elapsed_s = os.clock() - start,
			total_mb = stats:GetTotalMemoryUsageMb(),
			instance_count = stats.InstanceCount,
			physics_step_with_scripts_ms = stats.PhysicsStepTime * 1000,
		}
		if side == "CLIENT" then
			row.frame_ms = stats.FrameTime * 1000
			row.render_cpu_ms = stats.RenderCPUFrameTime * 1000
			row.render_gpu_ms = stats.RenderGPUFrameTime * 1000
		else
			row.heartbeat_ms = stats.HeartbeatTime * 1000
		end
		if tracking then
			local byTag = {}
			for _, tag in tags do
				byTag[tag.Name] = stats:GetMemoryUsageMbForTag(tag)
			end
			row.tags_mb = byTag
		end
		table.insert(samples, row)
	end
	return dataModel:GetService("HttpService"):JSONEncode({
		schema = "roblox-stats-memory-v1",
		side = side,
		place_id = tostring(dataModel.PlaceId),
		memory_tracking_enabled = tracking,
		samples = samples,
	})
end

return sampleStats
