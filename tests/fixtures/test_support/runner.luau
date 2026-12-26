-- Runs Runner under a stepped clock and a small DataModel, and prints what a
-- Studio console would show. Argument: harness root.
local fs = require("@std/fs")
local luau = require("@std/luau")

local _, harness = ...
local now = 0
local fps = 60
local waiting = {}
local cancelled = {}
local heartbeat = {}
local preRender = {}
local beats = 0

-- A stepped scheduler: each step moves the clock by one frame.
local clock = {}
function clock.spawn(work, ...)
	local thread = if type(work) == "thread" then work else coroutine.create(work)
	local ok, why = coroutine.resume(thread, ...)
	assert(ok, why)
	return thread
end
function clock.wait(seconds)
	table.insert(waiting, { at = now + (seconds or 0), thread = coroutine.running() })
	return coroutine.yield()
end
function clock.cancel(thread)
	cancelled[thread] = true
end

local function step()
	now += 1 / fps
	beats += 1
	for _, handler in table.clone(heartbeat) do
		handler()
	end
	-- Like an idle client, draw one frame for every four heartbeats.
	if beats % 4 == 0 then
		for _, handler in table.clone(preRender) do
			handler()
		end
	end
	local due = waiting
	waiting = {}
	for _, entry in due do
		if cancelled[entry.thread] then
			continue
		end
		if entry.at <= now then
			clock.spawn(entry.thread)
		else
			table.insert(waiting, entry)
		end
	end
end

local function finish(work)
	local thread = clock.spawn(work)
	local steps = 0
	while coroutine.status(thread) ~= "dead" do
		steps += 1
		assert(steps < 100000, "the run never ended")
		step()
	end
end

-- Instances with a name, a parent and attributes; every write is kept.
local log = {}
local function instance(class, name, parent)
	local self = { ClassName = class, Name = name, Parent = parent, attributes = {} }
	function self:GetAttribute(key)
		return self.attributes[key]
	end
	function self:SetAttribute(key, value)
		self.attributes[key] = value
		table.insert(log, `{self.Name}.{key}={tostring(value)}`)
	end
	function self:Destroy()
		self.Parent = nil
		table.insert(log, `{self.Name} destroyed`)
	end
	return self
end

local players = {}
local server = true
local services = {
	ServerStorage = instance("ServerStorage", "ServerStorage"),
	ReplicatedStorage = instance("ReplicatedStorage", "ReplicatedStorage"),
	Players = { GetPlayers = function() return players end },
	Workspace = { GetRealPhysicsFPS = function() return 240 end },
	RunService = {
		IsServer = function() return server end,
		IsRunning = function() return true end,
		Heartbeat = {
			Connect = function(_, handler)
				heartbeat = { handler }
				return { Disconnect = function() heartbeat = {} end }
			end,
		},
		PreRender = {
			Connect = function(_, handler)
				preRender = { handler }
				return { Disconnect = function() preRender = {} end }
			end,
		},
	},
}

local environment = setmetatable({
	game = { GetService = function(_, name) return assert(services[name], name) end },
	task = clock,
	os = { clock = function() return now end },
	Instance = { new = function(class) return instance(class, class) end },
	require = function(value) return value end,
}, { __index = _G })

local modules = { MicroProfilerCapture = {} }
local function load(name)
	environment.script = { Parent = modules }
	local source = fs.readFileToString(harness .. "/shared/test_support/" .. name .. ".luau")
	modules[name] = luau.load(luau.compile(source), name, environment)()
end
load("Codec")
load("Runner")
local Runner = modules.Runner

local function drive(id, spec)
	spec.id = id
	local driver = instance("Script", "LIVE.Probe", services.ServerStorage)
	driver.attributes = { RunId = id, Ready = true, Collected = true }
	finish(function()
		Runner.RunAsync(driver, spec)
	end)
	for key in driver.attributes do
		assert(key ~= "Progress" and key ~= "Error" and key ~= "Done", key .. " on a driver")
	end
end

local function waitSeconds(seconds)
	local begin = now
	while now - begin < seconds do
		clock.wait()
	end
end

-- A worst sample names its value, limit, index and context.
drive("series", {
	workload = function(context)
		local drift = context:series("DRIFT", 0.5)
		for frame, value in { 0.2, 0.731, 0.6 } do
			context:sample(drift, value, frame, function()
				assert(value > 0.7, "a detail was built for a sample that is not the worst")
				return "track=Walk"
			end)
		end
		context:within("DISTANCE", 15, 10, 2, "frame 9", "slope=40")
		local steady = context:series("STEADY", 1)
		context:sample(steady, 1)
		context:series("SILENT", 1)
	end,
})
drive("invalid", {
	workload = function(context)
		local ratio = context:series("RATIO", 1)
		context:sample(ratio, 0 / 0, 1)
		context:sample(ratio, 5, 2)
	end,
})

-- Each source is recorded with its directives, and a metric may count the
-- operations that one observation repeats.
local function subject(name, source)
	local module = instance("ModuleScript", name, services.ReplicatedStorage)
	module.Source = source
	return module
end
drive("timings", {
	subjects = {
		subject("Fast", "--!strict\r\n--!optimize 2\r\n--!native\r\nreturn 1\r\n"),
		subject("Late", "return 1\n--!native\n--!optimize 2\n"),
		subject("Plain", "--[[ --!native\n]]\n-- a note\n--!optimize 1\nreturn 1\n"),
	},
	workload = function(context)
		context:check(true, "ran")
	end,
	setup = function(context)
		for _, wrong in { 0, 1.5, -1 } do
			assert(not pcall(context.metric, context, "wrong", "load", "script", 10, wrong), "accepted")
		end
		-- A refused value names its field and its range.
		local _, id = pcall(context.series, context, "two words", 1)
		assert(string.find(id, 'series id must be 1 to 96 letters, digits or _ . : / -, not "two words"', 1, true), id)
		local _, limit = pcall(context.metric, context, "slow", "load", "script", 0)
		assert(string.find(limit, "thresholdMs must be a number above 0 and at most 600000, not 0", 1, true), limit)
		context:observe(context:metric("counted", "load", "setup", 10, 250), 0.002)
		context:observe(context:metric("whole", "load", "setup", 10), 0.002)
	end,
})

-- Cases hold their checks until their frame rate is known.
players = { { GetNetworkPing = function() return 0.05 end }, { GetNetworkPing = function() return 0.1204 end } }
drive("rates", {
	workload = function(context)
		fps = 30
		assert(context:case("steady-30", { frameRate = 30, tolerance = 2 }, function()
			waitSeconds(2.5)
			context:check(true, "ran")
		end) == "pass")
		assert(context:case("dips-60", { frameRate = 60, tolerance = 5 }, function()
			fps = 60
			waitSeconds(8)
			fps = 20
			waitSeconds(1)
			fps = 60
			waitSeconds(8)
			context:check(false, "a dropped failure")
		end) == "unrun")
		context:case("free", {}, function()
			context:check(true, "ran")
			waitSeconds(1.5)
		end)
	end,
})
drive("case-failure", {
	workload = function(context)
		fps = 60
		context:case("throws", {}, function()
			clock.wait()
			error("no character")
		end)
		context:case("drifts", { frameRate = 60, tolerance = 1 }, function()
			local drift = context:series("DRIFT", 0.5)
			clock.wait()
			context:sample(drift, 0.9, 1, "track=Run")
		end)
	end,
})
drive("case-timeout", {
	timeout = 2,
	workload = function(context)
		context:check(true, "ran")
		context:case("stuck", { frameRate = 60, tolerance = 1 }, function()
			while true do
				clock.wait()
			end
		end)
	end,
})

-- A run without a driver makes, publishes to and removes its own folder.
local function driverless(run, spec)
	log = {}
	spec.id = run
	finish(function()
		Runner.RunAsync(run, spec)
	end)
	print("LOG|" .. run .. "|" .. table.concat(log, "|"))
end
driverless("free-1", {
	collectionTimeout = 1,
	workload = function(context)
		assert(context.driver.Parent == services.ServerStorage, "the folder is not in ServerStorage")
		assert(context.driver.Archivable == false, "the folder would save with the place")
		context:progress("jump 1 of 2")
		context:case("jump", {}, function()
			clock.wait()
			context:check(false, "too low", "APEX")
		end)
		context.driver.attributes.Collected = true
	end,
})
server = false
driverless("free-2", {
	collectionTimeout = 1,
	workload = function(context)
		assert(context.driver.Parent == services.ReplicatedStorage, "a client cannot use ServerStorage")
		context:check(true, "ran")
	end,
})
-- With 60 heartbeats and 15 drawn frames a second, a client's case reads the drawn frames and a
-- server's case the heartbeats.
local function rated(run, target)
	drive(run, {
		workload = function(context)
			fps = 60
			context:check(true, "ran")
			context:case("rated", { frameRate = target, tolerance = 2 }, function()
				waitSeconds(4)
			end)
		end,
	})
end
rated("client-drawn", 15)
rated("client-idle", 60)
server = true
rated("server-beats", 60)
local ok, why = pcall(Runner.RunAsync, "bad id", { id = "x", workload = print })
assert(not ok and string.find(why, "invalid run ID", 1, true), tostring(why))
print("SCENARIOS|done")
