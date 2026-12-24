-- Appended to the studio_link Lute mock DataModel; `sessionProgram` wraps
-- src/studio_link/session.luau and `collectProgram` wraps src/studio_link/collect.luau.
local function call(program, request)
	local text = program(json.serialize(request))
	assert(string.sub(text, 1, 5) == "<<HR\n" and string.sub(text, -5) == "\nHR>>", "markers")
	return json.deserialize(string.sub(text, 6, -6)), #text
end
local function absent(value): boolean
	return value == nil or value == json.null
end

services.HttpService.JSONEncode = function(_, value)
	return json.serialize(value)
end
-- Chunks stay readable: the mock encodes each byte string as itself.
services.EncodingService = { Base64Encode = function(_, input)
	return input
end }
local now = 0
os = { clock = function()
	return now
end }
local onWait = nil
task = {
	spawn = function(run)
		run()
	end,
	wait = function(seconds)
		now += seconds
		if onWait then
			onWait()
		end
	end,
}
typeof = type
local probe = add(replicated, "Folder", "Probe")
local child = add(probe, "Folder", "A/B")
for _, instance in { probe, child } do
	instance.GetAttributes = function(self)
		return self.Attributes or {}
	end
end

-- Launch: a multiplayer test, or a Run when there are no clients.
local running = false
services.RunService = { IsRunning = function()
	return running
end, IsServer = function()
	return true
end }
local launched = {}
services.StudioTestService = {
	ExecuteMultiplayerTestAsync = function(_, clients, args)
		table.insert(launched, { clients, args.SkipReview })
		return "finished"
	end,
	ExecuteRunModeAsync = function(_, args)
		table.insert(launched, { 0, args.SkipReview })
		error("run refused")
	end,
	EndTest = function(_, reason)
		launched.ended = reason
	end,
}
assert(call(sessionProgram, { op = "launch", clients = 2, args = { SkipReview = true } }).status == "launching", "launch")
assert(call(sessionProgram, { op = "launch_status" }).launch == "done finished", "launch status")
call(sessionProgram, { op = "launch", clients = 0, args = { SkipReview = true } })
assert(string.find(call(sessionProgram, { op = "launch_status" }).launch, "^error .*run refused"), "run status")
assert(launched[1][1] == 2 and launched[2][1] == 0 and launched[2][2] == true, "launch calls")
assert(call(sessionProgram, { op = "end", reason = "over" }).status == "ending" and launched.ended == "over", "end")

running = true
local player = { Name = "Player1", GetNetworkPing = function()
	return 0.25
end }
services.Players = { GetPlayers = function()
	return { player }
end }
local ping = call(sessionProgram, { op = "ping" })
assert(ping.running and ping.server and ping.players == 1 and absent(ping.player), "server ping")
services.Players.LocalPlayer = player
assert(call(sessionProgram, { op = "ping" }).player == "Player1", "client ping")

-- Wait: done, error and progress attributes; false and empty text are not set.
local function wait(seen, seconds)
	return call(sessionProgram, {
		op = "wait",
		path = "ReplicatedStorage/Probe",
		attribute = "Done",
		error = "Error",
		progress = "Progress",
		seen = seen or json.null,
		seconds = seconds,
	})
end
probe:SetAttribute("Done", false)
probe:SetAttribute("Error", "")
local pending = wait(nil, 1)
assert(pending.status == "pending" and absent(pending.progress) and now >= 1, "pending until the hold ends")
probe:SetAttribute("Progress", "1/2")
local before = now
local progress = wait(nil, 5)
assert(progress.status == "pending" and progress.progress == "1/2" and now == before, "progress returns at once")
onWait = function()
	probe:SetAttribute("Done", 7)
end
local done = wait("1/2", 5)
assert(done.status == "done" and done.value == 7 and now == before + 0.25, "done")
onWait = nil
probe:SetAttribute("Error", "boom")
local failed = wait("1/2", 5)
assert(failed.status == "error" and failed.error == "boom", "error comes before done")
local missing = call(sessionProgram, { op = "wait", path = "ReplicatedStorage/None", attribute = "Done", error = "Error",
	progress = "Progress", seconds = 0 })
assert(missing.status == "missing", "missing")

-- Network: the first change keeps the originals, and a reset puts them back once.
local network = {}
for _, way in { "Inbound", "Outbound" } do
	for field, value in { MinDelayMs = 8, JitterMs = 0, LossPercent = 0 } do
		network[way .. "Network" .. field] = value
	end
end
settings = function()
	return { Network = network }
end
local function values(delay)
	local set = {}
	for name in network do
		set[name] = if string.find(name, "Delay") then delay else 0
	end
	return set
end
local set = call(sessionProgram, { op = "network", set = values(100) })
assert(set.before.InboundNetworkMinDelayMs == 8 and set.now.OutboundNetworkMinDelayMs == 100, "set")
assert(set.changed == false and set.ping_ms == 250 and set.player == "Player1", "first change")
assert(call(sessionProgram, { op = "network", set = values(200) }).changed == true, "second change")
local reset = call(sessionProgram, { op = "network", reset = true })
assert(reset.changed == true and network.InboundNetworkMinDelayMs == 8 and shared.__HarnessNetwork == nil, "reset")
network.InboundNetworkMinDelayMs = 30
assert(call(sessionProgram, { op = "network", reset = true }).changed == false, "nothing to reset")
assert(network.InboundNetworkMinDelayMs == 30, "a value set elsewhere stays")

-- Collect: values come back whole through pages under the budget.
local LONG = string.rep("0123456789", 1000)
probe.Attributes = { Long = LONG, Empty = "", Count = 0.1, Ok = true }
child:SetAttribute("Note", "x")
local BUDGET = 2000
local function collect(id, request)
	request.op, request.id, request.path = "start", id, "ReplicatedStorage/Probe"
	local start = call(collectProgram, request)
	local found, row, offset, pages = {}, 1, 0, 0
	while start.count > 0 do
		local page, size = call(collectProgram, { op = "page", id = id, row = row, offset = offset, budget = BUDGET })
		assert(size <= BUDGET + 100, "page " .. size)
		for _, item in page.items do
			if item.offset == 0 then
				table.insert(found, { item = item, text = "" })
			end
			assert(item.row == #found and item.offset == #found[#found].text, "chunk order")
			found[#found].text ..= item.data
		end
		pages += 1
		if absent(page.next) then
			break
		end
		row, offset = page.next[1], page.next[2]
	end
	return start, found, pages
end
local start, found, pages = collect("c1", {})
assert(start.count == 5 and #found == 5 and pages > 5, "every value")
local names = {}
for _, value in found do
	table.insert(names, value.item.path .. ":" .. value.item.name .. ":" .. value.item.type)
	assert(#value.text == value.item.bytes and string.find(value.item.digest, ":" .. #value.text .. "$"), "length")
end
assert(table.concat(names, " ") == "ReplicatedStorage/Probe:Count:number ReplicatedStorage/Probe:Empty:string "
	.. "ReplicatedStorage/Probe:Long:string ReplicatedStorage/Probe:Ok:boolean "
	.. "ReplicatedStorage/Probe/A%2FB:Note:string", table.concat(names, " "))
assert(found[3].text == LONG and found[2].text == "" and tonumber(found[1].text) == 0.1, "texts")
local named, some = collect("c2", { names = { "Ok", "Nope" } })
assert(named.absent[1] == "Nope" and #some == 1 and some[1].text == "true", "named values")
call(collectProgram, { op = "clear", id = "c1" })
assert(shared.__HarnessCollect.c1 == nil and shared.__HarnessCollect.c2, "clear drops one snapshot")
call(collectProgram, { op = "clear", id = "c2" })
assert(shared.__HarnessCollect == nil, "clear leaves nothing")
print("PROGRAMS_OK")
