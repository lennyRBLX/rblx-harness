-- Multi-client test sessions (shared.__HarnessSession holds the launch outcome in Edit):
-- `live` lists LIVE scripts and their Enabled flags, `flags` sets Enabled flags and restores
-- them on failure, `launch` starts ExecuteMultiplayerTestAsync in a spawned thread and
-- `launch_status` reads its outcome. In a test datamodel `players` counts players, `ping`
-- answers, `end` calls EndTest in a spawned thread and `wait` polls one attribute.
local RunService = game:GetService("RunService")

local function encode(value: any): string
	return reply(HttpService:JSONEncode(value))
end

local LIVE_ROOTS = { "ServerScriptService", "StarterPlayer", "ReplicatedFirst", "StarterGui", "Workspace" }

if Request.op == "live" then
	local rows = {}
	for _, name in LIVE_ROOTS do
		local service = game:FindFirstChildOfClass(name)
		if service then
			for _, item in service:GetDescendants() do
				if (item:IsA("Script") or item:IsA("LocalScript")) and string.sub(item.Name, 1, 5) == "LIVE." then
					local runContext = if item:IsA("Script") then (item :: Script).RunContext.Name else nil
					table.insert(rows, {
						path = instancePath(item),
						name = item.Name,
						class = item.ClassName,
						run_context = runContext,
						enabled = (item :: any).Enabled,
					})
				end
			end
		end
	end
	return encode({ running = RunService:IsRunning(), scripts = rows })
elseif Request.op == "flags" then
	if RunService:IsRunning() then
		return encode({ status = "refused", reason = "not-edit" })
	end
	local targets = {}
	for _, set in Request.set do
		local target, cause = resolve(set.path)
		if not target or not (target:IsA("Script") or target:IsA("LocalScript")) then
			return encode({ status = "refused", reason = "path-" .. tostring(cause or "not-script"), path = set.path })
		end
		table.insert(targets, { instance = target, enabled = set.enabled, original = (target :: any).Enabled })
	end
	local ok, failure = pcall(function()
		for _, target in targets do
			(target.instance :: any).Enabled = target.enabled
		end
	end)
	if not ok then
		for _, target in targets do
			pcall(function()
				(target.instance :: any).Enabled = target.original
			end)
		end
		return encode({ status = "refused", reason = "write", detail = tostring(failure) })
	end
	return encode({ status = "set", count = #targets })
elseif Request.op == "launch" then
	if RunService:IsRunning() then
		return encode({ status = "refused", reason = "not-edit" })
	end
	local StudioTestService = game:GetService("StudioTestService")
	local state = { Launch = "pending" }
	shared.__HarnessSession = state
	task.spawn(function()
		local ok, result = pcall(StudioTestService.ExecuteMultiplayerTestAsync, StudioTestService, Request.clients, Request.args)
		state.Launch = (if ok then "done " else "error ") .. tostring(result)
	end)
	return encode({ status = "launching" })
elseif Request.op == "launch_status" then
	local state = shared.__HarnessSession
	return encode({ launch = if type(state) == "table" then state.Launch else nil })
elseif Request.op == "players" then
	return encode({ players = #game:GetService("Players"):GetPlayers(), server = RunService:IsServer() })
elseif Request.op == "ping" then
	return encode({ ok = true })
elseif Request.op == "end" then
	local StudioTestService = game:GetService("StudioTestService")
	task.spawn(function()
		StudioTestService:EndTest(Request.reason)
	end)
	return encode({ status = "ending" })
elseif Request.op == "wait" then
	local deadline = os.clock() + Request.seconds
	local seen = false
	repeat
		local target = resolve(Request.path)
		if target then
			seen = true
			local value = target:GetAttribute(Request.attribute)
			if value ~= nil then
				local shown = if type(value) == "string" or type(value) == "boolean" or type(value) == "number"
					then value
					else tostring(value)
				return encode({ status = "done", value = shown })
			end
		end
		task.wait(0.25)
	until os.clock() >= deadline
	return encode({ status = if seen then "pending" else "missing" })
end
error("studio-session-op: unknown op " .. tostring(Request.op))
