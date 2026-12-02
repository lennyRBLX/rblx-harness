local LibMP = require("@rbx/LibMP")

local function readFrames(session, count)
	local first = session:GetFrameIdMin()
	local last = session:GetFrameIdMax()
	if first == 0 and last == 0 then
		return { available_frames = 0 }
	end
	assert(first > 0 and last >= first, "Invalid MicroProfiler frame range")
	local tickToMs = session:FetchGlobalDesc().TickToMsCpu
	assert(tickToMs > 0, "Missing CPU clock scale in MicroProfiler snapshot")
	local frames = {}
	for id = math.max(first, last - count + 1), last do
		local frame = session:GetFrameDesc(id)
		assert(frame and frame:FrameId() == id, "Missing MicroProfiler frame descriptor")
		local ticks = frame:TickEndCpu() - frame:TickStartCpu()
		assert(ticks >= 0, "Invalid MicroProfiler CPU frame interval")
		table.insert(frames, {
			frame_id = id,
			absolute_frame_id = frame:FrameAbsoluteId(),
			cpu_ms = ticks * tickToMs,
			incomplete = frame:IsIncomplete(),
			paused = frame:IsPaused(),
		})
	end
	return { available_frames = last - first + 1, frames = frames }
end

return function(count)
	assert(LibMP.Control:IsBackendReady(), "Studio MicroProfiler backend is unavailable")
	local snapshot = LibMP.Control:CaptureToBufferSync()
	assert(snapshot and buffer.len(snapshot) > 0, "Studio has no MicroProfiler snapshot")
	local session = assert(LibMP.Session.OpenFromBuffer(snapshot), "Cannot open Studio MicroProfiler snapshot")
	local ok, report = pcall(readFrames, session, count)
	session:Dispose()
	if not ok then error(report, 0) end
	return game:GetService("HttpService"):JSONEncode(report)
end
