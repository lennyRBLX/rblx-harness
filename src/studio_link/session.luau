-- Test sessions (shared.__HarnessSession holds the launch outcome in Edit): `live` lists LIVE
-- scripts and their Enabled flags, `flags` sets Enabled flags and restores them on failure,
-- `launch` starts a multiplayer test, or a Run without clients, in a spawned thread and
-- `launch_status` reads its outcome. In a test datamodel `ping` names its side and players,
-- `end` calls EndTest in a spawned thread and `wait` watches the done, error and progress
-- attributes of one instance. In a client `network` sets, resets or reads the network
-- conditions (shared.__HarnessNetwork holds the values from before the first change).
local RunService = game:GetService("RunService")

local function encode(value: any): string
	return reply(HttpService:JSONEncode(value))
end

local NETWORK = {
	"InboundNetworkMinDelayMs",
	"InboundNetworkJitterMs",
	"InboundNetworkLossPercent",
	"OutboundNetworkMinDelayMs",
	"OutboundNetworkJitterMs",
	"OutboundNetworkLossPercent",
}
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
		local ok, result
		if Request.clients == 0 then
			ok, result = pcall(StudioTestService.ExecuteRunModeAsync, StudioTestService, Request.args)
		else
			ok, result = pcall(StudioTestService.ExecuteMultiplayerTestAsync, StudioTestService, Request.clients, Request.args)
		end
		state.Launch = (if ok then "done " else "error ") .. tostring(result)
	end)
	return encode({ status = "launching" })
elseif Request.op == "launch_status" then
	local state = shared.__HarnessSession
	return encode({ launch = if type(state) == "table" then state.Launch else nil })
elseif Request.op == "ping" then
	local Players = game:GetService("Players")
	local player = Players.LocalPlayer
	return encode({
		running = RunService:IsRunning(),
		server = RunService:IsServer(),
		players = #Players:GetPlayers(),
		player = if player then player.Name else nil,
	})
elseif Request.op == "end" then
	local StudioTestService = game:GetService("StudioTestService")
	task.spawn(function()
		StudioTestService:EndTest(Request.reason)
	end)
	return encode({ status = "ending" })
elseif Request.op == "wait" then
	local function shown(value: any): any
		local kind = type(value)
		return if kind == "nil" or kind == "string" or kind == "boolean" or kind == "number" then value else tostring(value)
	end
	local deadline = os.clock() + Request.seconds
	local status, progress = "missing", nil
	repeat
		local target = resolve(Request.path)
		if target then
			status = "pending"
			progress = target:GetAttribute(Request.progress)
			local failure = target:GetAttribute(Request.error)
			if failure ~= nil and failure ~= false and failure ~= "" then
				return encode({ status = "error", error = shown(failure), progress = shown(progress) })
			end
			local value = target:GetAttribute(Request.attribute)
			if value ~= nil and value ~= false then
				return encode({ status = "done", value = shown(value), progress = shown(progress) })
			end
			if progress ~= nil and shown(progress) ~= Request.seen then
				break
			end
		end
		task.wait(0.25)
	until os.clock() >= deadline
	return encode({ status = status, progress = shown(progress) })
elseif Request.op == "network" then
	local network = settings().Network
	local function read(): { [string]: number }
		local values = {}
		for _, name in NETWORK do
			values[name] = network[name]
		end
		return values
	end
	local before = read()
	local original = shared.__HarnessNetwork
	if Request.set then
		shared.__HarnessNetwork = original or before
		for _, name in NETWORK do
			network[name] = Request.set[name]
		end
	elseif Request.reset and original then
		for _, name in NETWORK do
			network[name] = original[name]
		end
		shared.__HarnessNetwork = nil
	end
	local player = game:GetService("Players").LocalPlayer
	return encode({
		before = before,
		now = read(),
		changed = original ~= nil,
		player = player.Name,
		ping_ms = player:GetNetworkPing() * 1000,
	})
end
error("studio-session-op: unknown op " .. tostring(Request.op))
