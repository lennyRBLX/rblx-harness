local json = require("@std/json")
local snapshot = buffer.create(1)
local opens, copies, disposals, reads = 0, 0, 0, 0
local function value(v)
	return function() return v end
end
local session = {
	GetFrameIdMin = value(if available == 0 then 0 else 10),
	GetFrameIdMax = value(if available == 0 then 0 else 9 + available),
	FetchGlobalDesc = value({ TickToMsCpu = 0.5 }),
	GetFrameDesc = function(_, id)
		reads += 1
		assert(reads <= requested)
		return {
			FrameId = value(id), FrameAbsoluteId = value(id + (if id >= 45 then 500 else 400)),
			TickStartCpu = value(1000), TickEndCpu = value(if broken then 900 else 1000 + 2 * id),
			IsIncomplete = value(id == 49), IsPaused = value(id == 47),
		}
	end,
	Dispose = function() disposals += 1 end,
}
local mp = {
	Control = {
		IsBackendReady = value(true),
		CaptureToBufferSync = function()
			copies += 1
			return snapshot
		end,
	},
	Session = { OpenFromBuffer = function(b)
		assert(b == snapshot)
		opens += 1
		return session
	end },
}
local function require(name)
	assert(name == "@rbx/LibMP")
	return mp
end
local game = { GetService = function(_, name)
	assert(name == "HttpService")
	return { JSONEncode = function(_, report) return json.serialize(report) end }
end }
