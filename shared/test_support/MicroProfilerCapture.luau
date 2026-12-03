local EncodingService = game:GetService("EncodingService")
local HttpService = game:GetService("HttpService")
local ReplicatedStorage = game:GetService("ReplicatedStorage")

local Capture = {}
local MAX_BYTES = 128 * 1024 * 1024
local RETAIN_SECONDS = 300
local WORST_COUNT = 5
local SCOPE_COUNT = 8
local CHUNK_BYTES = 64 * 1024
Capture.RunnerFolder = "__HarnessMicroProfilerCapture"

local function registry()
	if not shared.__HarnessMicroProfiler then
		shared.__HarnessMicroProfiler = { entries = {}, busy = false }
	end
	return shared.__HarnessMicroProfiler
end

-- Studio can place the two clock words 24 bytes after the positions expected by
-- the supplied package. Normalize that clock header at the package's backend boundary.
local function normalizeClockHeader(data, offset, size)
	if size < 184 or buffer.readstring(data, offset + 4, 4) ~= "A0BF"
		or buffer.readu16(data, offset + 8) ~= 0x0308
		or buffer.readu32(data, offset + 136) ~= 0x041A
		or buffer.readu32(data, offset + 144) ~= 64
		or buffer.readu32(data, offset + 148) ~= 64
		or buffer.readu32(data, offset + 152) ~= 0
		or buffer.readu32(data, offset + 156) ~= 0 then
		return
	end
	local cpu = buffer.readf32(data, offset + 176)
	local gpu = buffer.readf32(data, offset + 180)
	if cpu > 0 and cpu < 1 and gpu > 0 and gpu < 1 then
		buffer.copy(data, offset + 152, data, offset + 176, 8)
	end
end

local function profilerBackend()
	local service = game:GetService("MicroProfilerService")
	return {
		ProcessCommand = function(...)
			return service:ProcessCommand(...)
		end,
		GetDataSize = function(slot)
			return service:GetDataSize(slot)
		end,
		GetDataInRange = function(slot, offset, size, destination, destinationOffset)
			local copied = service:GetDataInRange(slot, offset, size, destination, destinationOffset)
			if slot == 0 and offset == 0 then
				normalizeClockHeader(destination, destinationOffset, copied)
			end
			return copied
		end,
	}
end

local function memoryCounters(capture)
	local catalog = capture.Counters
	local out = {}
	for _, counter in catalog.Counters do
		if counter.FirstChildId ~= 0 then continue end
		local series = catalog.SeriesById[counter.CounterId]
		if not series or #series.Samples == 0 then continue end
		local names = { counter.Name }
		local parent = catalog.CountersById[counter.ParentId]
		while parent and #names < 128 do
			table.insert(names, 1, parent.Name)
			parent = catalog.CountersById[parent.ParentId]
		end
		if parent or names[1] ~= "memory" or #names < 2 then continue end
		table.insert(out, { Name = "/" .. table.concat(names, "/"), Samples = series.Samples })
	end
	table.sort(out, function(a, b) return a.Name < b.Name end)
	return out
end

local function topScopes(scopes)
	return table.move(scopes, 1, math.min(#scopes, SCOPE_COUNT), 1, {})
end

local function reportCapture(client, capture, side)
	local frames, metadata, candidates, detailed, absoluteIds = {}, {}, {}, {}, {}
	for _, frame in capture.DetailedFrames do
		detailed[frame.FrameAbsoluteId] = frame
	end
	local firstTick = capture.Frames[1].TickStartCpu
	for i, frame in capture.Frames do
		absoluteIds[frame.FrameId] = frame.FrameAbsoluteId
		local coverage = capture.EventCoverageByFrameAbsoluteId[frame.FrameAbsoluteId]
		local cpuPartial = not coverage or not coverage.HasCpuData or coverage.IsPartial
		local gpuPartial = not coverage or not coverage.HasGpuData or coverage.IsGpuPartial
		frames[i] = {
			frame_id = frame.FrameId,
			absolute_frame_id = frame.FrameAbsoluteId,
			start_ms = (frame.TickStartCpu - firstTick) * capture.TickToMsCpu,
			end_ms = (frame.TickEndCpu - firstTick) * capture.TickToMsCpu,
			cpu_ms = frame.DurationCpuMilliseconds,
			paused = frame.IsPaused,
			incomplete = frame.IsIncomplete,
			cpu_partial = cpuPartial,
			gpu_partial = gpuPartial,
			coverage = coverage,
		}
		metadata[i] = {
			AbsoluteFrameId = frame.FrameAbsoluteId,
			Incomplete = frame.IsIncomplete,
			CpuPartial = cpuPartial,
			GpuPartial = gpuPartial,
			Coverage = coverage,
		}
		if not frame.IsPaused and not frame.IsIncomplete then
			table.insert(candidates, i)
		end
	end
	table.sort(candidates, function(a, b)
		if frames[a].cpu_ms == frames[b].cpu_ms then return a < b end
		return frames[a].cpu_ms > frames[b].cpu_ms
	end)

	local worst = {}
	for rank = 1, math.min(#candidates, WORST_COUNT) do
		local i = candidates[rank]
		local row = frames[i]
		local result = table.clone(row)
		if detailed[row.absolute_frame_id] then
			-- AnalyzeFrame accepts either ID. Use a single-frame view to disambiguate them.
			local frameCapture = table.clone(capture)
			frameCapture.DetailedFrames = { detailed[row.absolute_frame_id] }
			local analysis = client:AnalyzeFrame(frameCapture, row.absolute_frame_id)
			result.cpu_scopes = topScopes(analysis.Scopes)
			result.gpu_scopes = topScopes(analysis.GpuScopes)
			result.script_scopes = topScopes(analysis.ScriptScopes)
			if analysis.HasGpuData then result.gpu_active_ms = analysis.GpuActiveMilliseconds end
			result.cpu_unmatched_exits = analysis.UnmatchedExitCount
			result.cpu_open_scopes = analysis.OpenScopeCount
			result.gpu_unmatched_exits = analysis.UnmatchedGpuExitCount
			result.gpu_open_scopes = analysis.OpenGpuScopeCount
			metadata[i].CpuUnmatchedScopes = analysis.UnmatchedExitCount
			metadata[i].CpuOpenScopes = analysis.OpenScopeCount
		end
		worst[rank] = result
	end
	local memory = memoryCounters(capture)
	local leafCounters = {}
	for i, counter in memory do
		local peak = 0
		for _, sample in counter.Samples do peak = math.max(peak, sample.Value) end
		local last = counter.Samples[#counter.Samples]
		leafCounters[i] = {
			name = counter.Name,
			frame_id = last.FrameId,
			absolute_frame_id = absoluteIds[last.FrameId],
			value_bytes = last.Value,
			peak_bytes = peak,
			sample_count = #counter.Samples,
		}
	end
	return {
		schema = "roblox-microprofiler-frames-v2",
		place_id = tostring(game.PlaceId),
		requested_duration_seconds = capture.RequestedDurationSeconds,
		actual_duration_seconds = capture.ActualDurationSeconds,
		frames = frames,
		worst_frames = worst,
		memory_counters = leafCounters,
	}, { Side = side, Frames = metadata, Memory = memory }
end

local function encode(text)
	assert(#text <= MAX_BYTES, "MicroProfiler export exceeds 128 MiB")
	return buffer.tostring(EncodingService:Base64Encode(buffer.fromstring(text)))
end

local function writeExports(client, capture, side)
	assert(#capture.Frames > 0, "MicroProfiler captured no frames")
	local report, metadata = reportCapture(client, capture, side)
	local options = { DumpHost = game.Name .. " / " .. side, Compress = true }
	local viewerScript = client:ExportRobloxViewerData(capture, options)
	local prefix = "function InitDataImpl() {\n\tvar CaptureData = "
	local suffix = ";\n\twindow.DumpHost"
	assert(string.sub(viewerScript, 1, #prefix) == prefix, "Unexpected package viewer export")
	local finish = assert(string.find(viewerScript, suffix, #prefix + 1, true), "Missing viewer data")
	local viewerData = string.sub(viewerScript, #prefix + 1, finish - 1)
	assert(string.sub(viewerData, -1) == "}", "Expected a viewer data object")
	viewerData = string.sub(viewerData, 1, -2) .. ',"Harness":' .. HttpService:JSONEncode(metadata) .. "}"
	task.wait()
	return {
		report = encode(HttpService:JSONEncode(report)),
		viewer_data = encode(viewerData),
		html = encode(client:ExportHtml(capture, options)),
	}
end

local function setStatus(entry, status)
	entry.status = status
	if entry.folder and entry.folder.Parent then
		entry.folder:SetAttribute("Status", status)
	end
end

local function publish(folder, exports)
	for kind, text in exports do
		local export = Instance.new("Folder")
		export.Name = kind
		export:SetAttribute("Size", #text)
		export.Parent = folder
		for offset = 1, #text, CHUNK_BYTES do
			local chunk = Instance.new("StringValue")
			chunk.Name = tostring(offset)
			chunk.Value = string.sub(text, offset, offset + CHUNK_BYTES - 1)
			chunk.Parent = export
			if (offset - 1) % (16 * CHUNK_BYTES) == 0 then task.wait() end
		end
	end
end

function Capture.Stage(key, run)
	local state = registry()
	local entry = { status = "pending", run = run }
	if typeof(key) == "Instance" then
		assert(not key:FindFirstChild(Capture.RunnerFolder), "A capture is already staged for this driver")
		local folder = Instance.new("Folder")
		folder.Name = Capture.RunnerFolder
		folder:SetAttribute("RunId", run)
		folder:SetAttribute("Status", "pending")
		folder.Parent = key
		entry.folder = folder
	else
		assert(not state.entries[key], "A capture is already staged for this run")
	end
	state.entries[key] = entry
	task.delay(RETAIN_SECONDS, function()
		if state.entries[key] == entry then state.entries[key] = nil end
		if entry.folder and entry.folder.Parent then entry.folder:Destroy() end
	end)
	return entry
end

function Capture.Get(key)
	return registry().entries[key]
end

function Capture.Release(key)
	local entries = registry().entries
	local entry = entries[key]
	if entry then entry.exports = nil end
	entries[key] = nil
end

function Capture.RunAsync(entry, side, seconds, frames)
	local state = registry()
	local ok, exports = pcall(function()
		assert(not state.busy, "MicroProfiler is already capturing in this datamodel")
		local packages = assert(ReplicatedStorage:FindFirstChild("Packages"), "Packages asset is missing")
		local module = assert(packages:FindFirstChild("MicroProfiler"), "MicroProfiler package is missing")
		local MicroProfiler = require(module)
		assert(not state.busy, "MicroProfiler is already capturing in this datamodel")
		setStatus(entry, "recording")
		local client = MicroProfiler.new(profilerBackend())
		state.busy = true
		local captured, capture = pcall(function()
			return client:CaptureAsync(seconds, frames)
		end)
		local disabled, disableError = pcall(function()
			assert(client:EnableProfiler(false).Accepted, "MicroProfiler rejected disable")
		end)
		local exported, result = pcall(function()
			setStatus(entry, "exporting")
			assert(disabled, tostring(disableError))
			assert(captured, tostring(capture))
			return writeExports(client, capture, side)
		end)
		local destroyed, destroyError = pcall(function() client:Destroy() end)
		state.busy = false
		assert(destroyed, tostring(destroyError))
		assert(exported, tostring(result))
		if entry.folder then
			publish(entry.folder, result)
		else
			entry.exports = result
		end
	end)
	if ok then
		setStatus(entry, "complete")
	else
		entry.error = string.sub(tostring(exports), 1, 1024)
		if entry.folder and entry.folder.Parent then
			entry.folder:ClearAllChildren()
			entry.folder:SetAttribute("Error", entry.error)
		end
		setStatus(entry, "failed")
	end
end

return table.freeze(Capture)
