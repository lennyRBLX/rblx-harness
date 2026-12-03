local function fromRunner(capture, request, http)
	local driver = game
	for _, name in request.runner_path do
		driver = assert(driver:FindFirstChild(name), "Cannot find profiling test driver: " .. name)
	end
	local run = driver:GetAttribute("RunId")
	assert(not run or run == request.run_id, "Profiling test RunId does not match")
	local folder = driver:FindFirstChild(capture.RunnerFolder)
	if not folder then
		assert(request.action == "status", "Runner capture has expired")
		assert(driver:GetAttribute("ProfilerState") ~= "saved", "Runner capture is already saved")
		return http:JSONEncode({ status = "pending" })
	end
	assert(folder:GetAttribute("RunId") == request.run_id, "Profiling test RunId does not match")

	local status = folder:GetAttribute("Status")
	if request.action == "status" then
		local sizes
		if status == "complete" then
			sizes = {}
			for _, export in folder:GetChildren() do sizes[export.Name] = export:GetAttribute("Size") end
		end
		return http:JSONEncode({ status = status, error = folder:GetAttribute("Error"), sizes = sizes })
	end

	assert(status == "complete", "MicroProfiler capture is still running")
	if request.action == "read" then
		local export = assert(folder:FindFirstChild(request.kind), "Unknown profiler export")
		local chunk = assert(export:FindFirstChild(tostring(request.first)), "Missing profiler export chunk")
		return chunk.Value
	elseif request.action == "release" then
		folder:Destroy()
		driver:SetAttribute("ProfilerState", "saved")
		return "released"
	end
	error("Unknown profiler capture action")
end

return function(capture, request)
	local http = game:GetService("HttpService")
	if request.runner_path then return fromRunner(capture, request, http) end

	local key = request.token
	if request.action == "start" then
		local entry = capture.Stage(key)
		task.defer(capture.RunAsync, entry, request.side, request.seconds, request.frames)
		return "started"
	end

	local entry = assert(capture.Get(key), "MicroProfiler capture expired")
	if request.action == "status" then
		local sizes
		if entry.exports then
			sizes = {}
			for kind, export in entry.exports do
				sizes[kind] = #export
			end
		end
		return http:JSONEncode({ status = entry.status, error = entry.error, sizes = sizes })
	end

	assert(entry.status == "complete", "MicroProfiler capture is still running")
	if request.action == "read" then
		local export = assert(entry.exports[request.kind], "Unknown profiler export")
		return string.sub(export, request.first, request.last)
	elseif request.action == "release" then
		capture.Release(key)
		return "released"
	end
	error("Unknown profiler capture action")
end
