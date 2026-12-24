local json = require("@std/json")
local calls = {}
local function log(call)
	table.insert(calls, call)
end

-- Stands in for JSONEncode, which refuses a string that is not UTF-8 and writes a non-finite
-- number as invalid JSON.
local function encode(value)
	local function check(item)
		if type(item) == "string" then
			assert(utf8.len(item), "Can't convert to JSON")
		elseif type(item) == "number" then
			assert(math.abs(item) < math.huge, "invalid JSON number")
		elseif type(item) == "table" then
			for key, child in item do
				check(key)
				check(child)
			end
		end
	end
	check(value)
	return json.serialize(value)
end

local function frame(id, start, duration)
	return {
		FrameId = id,
		FrameAbsoluteId = 100 + id,
		TickStartCpu = start,
		TickEndCpu = start + duration,
		DurationCpuMilliseconds = duration,
		IsIncomplete = false,
		IsPaused = false,
	}
end

-- Frames 102 and 103 are the slowest, and their CPU events are missing in part or in full.
local frames = { frame(100, 10, 16), frame(101, 26, 30), frame(102, 56, 40), frame(103, 96, 50) }
local data = {
	Frames = frames,
	DetailedFrames = { frames[1], frames[2], frames[3] },
	RequestedDurationSeconds = 0.5,
	ActualDurationSeconds = 0.53,
	TickToMsCpu = 1,
	EventCoverageByFrameAbsoluteId = {
		[200] = { HasCpuData = true, HasGpuData = false, IsPartial = false, IsGpuPartial = true },
		[201] = { HasCpuData = true, HasGpuData = true, IsPartial = false, IsGpuPartial = false },
		[202] = { HasCpuData = true, HasGpuData = true, IsPartial = true, IsGpuPartial = false },
		[203] = { HasCpuData = false, HasGpuData = false, IsPartial = true, IsGpuPartial = false },
	},
	Counters = {
		Counters = {
			{ CounterId = 1, Name = "memory", FirstChildId = 2 },
			{ CounterId = 2, Name = "LuaHeap", FirstChildId = 0, ParentId = 1 },
			{ CounterId = 3, Name = "other", FirstChildId = 0 },
		},
		CountersById = { { CounterId = 1, Name = "memory", FirstChildId = 2 } },
		SeriesById = {
			{ Samples = { { FrameId = 101, Value = 200 } } },
			{ Samples = { { FrameId = 101, Value = 50 } } },
			{ Samples = { { FrameId = 101, Value = 100 } } },
		},
	},
}

local timer = { TimerId = 7, Name = "Script_Move", GroupId = 1 }
data.Descriptors = {
	Timers = { timer },
	TimersById = { [7] = timer },
	Groups = { { GroupId = 1, Name = "Script" } },
	Threads = { { ThreadId = 2, Name = "RBX Main" } },
	ScriptNamesByTimerId = { [7] = "Move" },
}
if unreadable then
	-- Names cut inside a character, and a counter sample that is not a number.
	timer.Name = "Script_Caf\xC3"
	data.Descriptors.ScriptNamesByTimerId[7] = "Caf\xC3"
	data.Descriptors.Groups[1].Name = "\xFF"
	data.Descriptors.Threads[1].Name = "\xFF"
	data.Counters.Counters[3].Name = "\xFF"
	table.insert(data.Counters.SeriesById[2].Samples, 1, { FrameId = 100, Value = 0 / 0 })
end

local client = {}
function client:CaptureAsync(seconds, count)
	log("capture")
	assert(seconds == 0.5 and count == 32, "unexpected capture bounds")
	if failure == "capture" then error("capture error") end
	return data
end
function client:EnableProfiler(enabled)
	assert(enabled == false)
	log("disable")
	return { Accepted = failure ~= "disable" }
end
function client:AnalyzeFrame(capture, id)
	assert(#capture.DetailedFrames == 1 and capture.DetailedFrames[1].FrameAbsoluteId == id)
	return {
		Scopes = { { Name = "CPU" } },
		GpuScopes = { { Name = "GPU" } },
		ScriptScopes = {
			{ Name = "Script" },
			{ Name = timer.Name, ScriptName = data.Descriptors.ScriptNamesByTimerId[7] },
		},
		HasGpuData = id == 201,
		GpuActiveMilliseconds = 5,
		UnmatchedExitCount = 1,
		OpenScopeCount = 2,
	}
end
function client:ExportRobloxViewerData(capture)
	log("viewer")
	if failure == "export" then error("export error") end
	local descriptors = capture.Descriptors
	encode({ descriptors.Timers, descriptors.Groups, descriptors.Threads, capture.Counters.Counters })
	for _, series in capture.Counters.SeriesById do
		encode(series.Samples)
	end
	return 'function InitDataImpl() {\n\tvar CaptureData = {"Format":"RobloxMicroProfiler.InitData.v1"};\n\twindow.DumpHost'
end
function client:ExportHtml(_, options)
	assert(options.Compress)
	log("html")
	return "<!doctype html>"
end
function client:Destroy() log("destroy") end

local service = {
	GetDataInRange = function(_, _, _, _, destination, offset)
		buffer.writestring(destination, offset + 4, "A0BF")
		buffer.writeu16(destination, offset + 8, 0x0308)
		buffer.writeu32(destination, offset + 136, 0x041A)
		buffer.writeu32(destination, offset + 144, 64)
		buffer.writeu32(destination, offset + 148, 64)
		buffer.writef32(destination, offset + 176, 0.125)
		buffer.writef32(destination, offset + 180, 0.25)
		return 184
	end,
}
local module = { new = function(backend)
	local data = buffer.create(188)
	assert(backend.GetDataInRange(0, 0, 184, data, 4) == 184)
	assert(buffer.readf32(data, 156) == 0.125 and buffer.readf32(data, 160) == 0.25)
	log("new")
	return client
end }
local packages = { FindFirstChild = function(_, name) assert(name == "MicroProfiler") return module end }
local services = {
	MicroProfilerService = service,
	ReplicatedStorage = { FindFirstChild = function(_, name) assert(name == "Packages") return packages end },
	HttpService = { JSONEncode = function(_, data) return encode(data) end },
	EncodingService = { Base64Encode = function(_, data) return data end },
}
local game = {
	Name = "Fixture", PlaceId = 123,
	GetService = function(_, name) return assert(services[name]) end,
}
local function require(moduleScript)
	assert(moduleScript == module)
	return module
end
local shared = {}
local task = { delay = function() end, wait = function() end }
