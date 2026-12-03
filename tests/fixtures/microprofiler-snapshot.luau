local json = require("@std/json")
local calls = {}
local function log(call)
	table.insert(calls, call)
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

local frames = { frame(100, 10, 16), frame(101, 26, 30) }
local data = {
	Frames = frames,
	DetailedFrames = frames,
	RequestedDurationSeconds = 0.5,
	ActualDurationSeconds = 0.53,
	TickToMsCpu = 1,
	EventCoverageByFrameAbsoluteId = {
		[200] = { HasCpuData = true, HasGpuData = false, IsPartial = false, IsGpuPartial = true },
		[201] = { HasCpuData = true, HasGpuData = true, IsPartial = false, IsGpuPartial = false },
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
		ScriptScopes = { { Name = "Script" } },
		HasGpuData = id == 201,
		GpuActiveMilliseconds = 5,
		UnmatchedExitCount = 1,
		OpenScopeCount = 2,
	}
end
function client:ExportRobloxViewerData()
	log("viewer")
	if failure == "export" then error("export error") end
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
	HttpService = { JSONEncode = function(_, data) return json.serialize(data) end },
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
