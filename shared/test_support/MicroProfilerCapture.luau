const VIEWER_PREFIX = "function InitDataImpl() {\n\tvar CaptureData = "
const RUNNER_FOLDER = "__HarnessMicroProfilerCapture"
const VIEWER_SUFFIX = ";\n\twindow.DumpHost"
const MAX_BYTES = 128 * 1024 * 1024
const STATUS_ATTRIBUTE = "Status"
const RUN_ID_ATTRIBUTE = "RunId"
const ERROR_ATTRIBUTE = "Error"
const CHUNK_BYTES = 64 * 1024
const SIZE_ATTRIBUTE = "Size"
const RETAIN_SECONDS = 300
const SCOPE_COUNT = 8
const WORST_COUNT = 5

const MicroProfilerService = game:GetService("MicroProfilerService")
const ReplicatedStorage = game:GetService("ReplicatedStorage")
const EncodingService = game:GetService("EncodingService")
const HttpService = game:GetService("HttpService")

type Entry = {
	status: string,
	run: string?,
	folder: Folder?,
	exports: { [string]: string }?,
	error: string?,
}

const m = {
	RunnerFolder = RUNNER_FOLDER,
}

-- privates

local function registry()
	if not shared.__HarnessMicroProfiler then
		shared.__HarnessMicroProfiler = { entries = {}, busy = false }
	end
	return shared.__HarnessMicroProfiler
end

-- Rethrows a failed write unchanged, as the unguarded call did.
local function setAttribute(instance: Instance, name: string, value: any)
	const ok, err = pcall(instance.SetAttribute, instance, name, value)
	if not ok then
		error(err, 0)
	end
end

-- Studio can place the two clock words 24 bytes after the positions
-- expected by the supplied package. Normalize that clock header at the
-- package's backend boundary.
local function normalizeClockHeader(data, offset, size)
	if size < 184 or buffer.readstring(data, offset + 4, 4) ~= "A0BF"
		or buffer.readu16(data, offset + 8) ~= 0x0308
		or buffer.readu32(data, offset + 136) ~= 0x041A
		or buffer.readu32(data, offset + 144) ~= 64
		or buffer.readu32(data, offset + 148) ~= 64
		or buffer.readu32(data, offset + 152) ~= 0
		or buffer.readu32(data, offset + 156) ~= 0
	then
		return
	end

	const cpu = buffer.readf32(data, offset + 176)
	const gpu = buffer.readf32(data, offset + 180)
	if cpu > 0 and cpu < 1 and gpu > 0 and gpu < 1 then
		buffer.copy(data, offset + 152, data, offset + 176, 8)
	end
end

local function profilerBackend()
	return {
		ProcessCommand = function(...)
			return MicroProfilerService:ProcessCommand(...)
		end,
		GetDataSize = function(slot)
			return MicroProfilerService:GetDataSize(slot)
		end,
		GetDataInRange = function(slot, offset, size, destination, destinationOffset)
			const copied = MicroProfilerService:GetDataInRange(
				slot,
				offset,
				size,
				destination,
				destinationOffset
			)
			if slot == 0 and offset == 0 then
				normalizeClockHeader(destination, destinationOffset, copied)
			end
			return copied
		end,
	}
end

local function memoryCounters(capture)
	const catalog = capture.Counters
	const out = {}
	for _, counter in catalog.Counters do
		if counter.FirstChildId ~= 0 then
			continue
		end

		const series = catalog.SeriesById[counter.CounterId]
		if not series or #series.Samples == 0 then
			continue
		end

		const names = { counter.Name }
		local parent = catalog.CountersById[counter.ParentId]
		while parent and #names < 128 do
			table.insert(names, 1, parent.Name)
			parent = catalog.CountersById[parent.ParentId]
		end
		if parent or names[1] ~= "memory" or #names < 2 then
			continue
		end

		table.insert(out, { Name = "/" .. table.concat(names, "/"), Samples = series.Samples })
	end

	table.sort(out, function(a, b)
		return a.Name < b.Name
	end)
	return out
end

local function topScopes(scopes)
	return table.move(scopes, 1, math.min(#scopes, SCOPE_COUNT), 1, {})
end

local function reportCapture(client, capture, side)
	const frames, metadata, candidates, detailed, absoluteIds = {}, {}, {}, {}, {}
	for _, frame in capture.DetailedFrames do
		detailed[frame.FrameAbsoluteId] = frame
	end

	const firstTick = capture.Frames[1].TickStartCpu
	for i, frame in capture.Frames do
		absoluteIds[frame.FrameId] = frame.FrameAbsoluteId
		const coverage = capture.EventCoverageByFrameAbsoluteId[frame.FrameAbsoluteId]
		const cpuPartial = not coverage or not coverage.HasCpuData or coverage.IsPartial
		const gpuPartial = not coverage or not coverage.HasGpuData or coverage.IsGpuPartial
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
		if not frame.IsPaused and not frame.IsIncomplete and not cpuPartial then
			table.insert(candidates, i)
		end
	end

	table.sort(candidates, function(a, b)
		if frames[a].cpu_ms == frames[b].cpu_ms then
			return a < b
		end

		return frames[a].cpu_ms > frames[b].cpu_ms
	end)

	const worst = {}
	for rank = 1, math.min(#candidates, WORST_COUNT) do
		const i = candidates[rank]
		const row = frames[i]
		const result = table.clone(row)
		if detailed[row.absolute_frame_id] then
			-- AnalyzeFrame accepts either ID. Use a single-frame view to
			-- disambiguate them.
			const frameCapture = table.clone(capture)
			frameCapture.DetailedFrames = { detailed[row.absolute_frame_id] }
			const analysis = client:AnalyzeFrame(frameCapture, row.absolute_frame_id)
			result.cpu_scopes = topScopes(analysis.Scopes)
			result.gpu_scopes = topScopes(analysis.GpuScopes)
			result.script_scopes = topScopes(analysis.ScriptScopes)
			if analysis.HasGpuData then
				result.gpu_active_ms = analysis.GpuActiveMilliseconds
			end

			result.cpu_unmatched_exits = analysis.UnmatchedExitCount
			result.cpu_open_scopes = analysis.OpenScopeCount
			result.gpu_unmatched_exits = analysis.UnmatchedGpuExitCount
			result.gpu_open_scopes = analysis.OpenGpuScopeCount
			metadata[i].CpuUnmatchedScopes = analysis.UnmatchedExitCount
			metadata[i].CpuOpenScopes = analysis.OpenScopeCount
		end
		worst[rank] = result
	end

	const memory = memoryCounters(capture)
	const leafCounters = {}
	for i, counter in memory do
		local peak = 0
		for _, sample in counter.Samples do
			peak = math.max(peak, sample.Value)
		end

		const last = counter.Samples[#counter.Samples]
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

-- The package reads names as raw bytes and counter samples as raw doubles.
-- JSONEncode refuses a name that is not UTF-8 and writes a non-finite
-- sample as invalid JSON. Give such a name the package's label for an
-- unknown ID, and drop the sample.
local function clearUnreadable(capture)
	const descriptors, counters = capture.Descriptors, capture.Counters
	const lists = {
		Timer = descriptors.Timers,
		Group = descriptors.Groups,
		Thread = descriptors.Threads,
		Counter = counters.Counters,
	}
	for kind, list in lists do
		for _, descriptor in list do
			if not utf8.len(descriptor.Name) then
				descriptor.Name = `{kind} #{descriptor[kind .. "Id"]}`
			end
		end
	end

	const scriptNames = descriptors.ScriptNamesByTimerId
	for id, name in scriptNames do
		if not utf8.len(name) then
			scriptNames[id] = `Timer #{id}`
		end
	end

	for _, series in counters.SeriesById do
		for i = #series.Samples, 1, -1 do
			const value = series.Samples[i].Value
			if value ~= value or math.abs(value) == math.huge then
				table.remove(series.Samples, i)
			end
		end
	end
end

local function writeExportsAsync(client, capture, side)
	assert(#capture.Frames > 0, "MicroProfiler captured no frames")
	clearUnreadable(capture)
	const report, metadata = reportCapture(client, capture, side)
	const options = { DumpHost = game.Name .. " / " .. side, Compress = true }
	const viewerScript = client:ExportRobloxViewerData(capture, options)
	const prefixEnd = #VIEWER_PREFIX
	const prefix = string.sub(viewerScript, 1, prefixEnd)
	assert(prefix == VIEWER_PREFIX, "Unexpected package viewer export")
	const finish = string.find(viewerScript, VIEWER_SUFFIX, prefixEnd + 1, true)
	assert(finish, "Missing viewer data")
	local viewerData = string.sub(viewerScript, prefixEnd + 1, finish - 1)
	assert(string.sub(viewerData, -1) == "}", "Expected a viewer data object")
	const harness = HttpService:JSONEncode(metadata)
	viewerData = string.sub(viewerData, 1, -2) .. ',"Harness":' .. harness .. "}"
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
		setAttribute(entry.folder, STATUS_ATTRIBUTE, status)
	end
end

local function publishAsync(folder, exports)
	for kind, text in exports do
		const export = Instance.new("Folder")
		export.Name = kind
		setAttribute(export, SIZE_ATTRIBUTE, #text)
		export.Parent = folder
		for offset = 1, #text, CHUNK_BYTES do
			const chunk = Instance.new("StringValue")
			chunk.Name = tostring(offset)
			chunk.Value = string.sub(text, offset, offset + CHUNK_BYTES - 1)
			chunk.Parent = export
			if (offset - 1) % (16 * CHUNK_BYTES) == 0 then
				task.wait()
			end
		end
	end
end

-- publics

function m.Stage(key: unknown, run: string?): Entry
	const state = registry()
	const entry: Entry = { status = "pending", run = run }
	if typeof(key) == "Instance" then
		assert(not key:FindFirstChild(RUNNER_FOLDER), "A capture is already staged for this driver")
		const folder = Instance.new("Folder")
		folder.Name = RUNNER_FOLDER
		setAttribute(folder, RUN_ID_ATTRIBUTE, run)
		setAttribute(folder, STATUS_ATTRIBUTE, "pending")
		folder.Parent = key
		entry.folder = folder
	else
		assert(not state.entries[key], "A capture is already staged for this run")
	end

	state.entries[key] = entry
	task.delay(RETAIN_SECONDS, function()
		if state.entries[key] == entry then
			state.entries[key] = nil
		end

		if entry.folder and entry.folder.Parent then
			entry.folder:Destroy()
		end
	end)
	return entry
end

function m.Get(key: unknown): Entry?
	return registry().entries[key]
end

function m.Release(key: unknown): ()
	const entries = registry().entries
	const entry = entries[key]
	if entry then
		entry.exports = nil
	end

	entries[key] = nil
end

function m.RunAsync(entry: Entry, side: string, seconds: number, frames: number): ()
	const state = registry()
	const ok, exports = pcall(function()
		assert(not state.busy, "MicroProfiler is already capturing in this datamodel")
		const packages = assert(
			ReplicatedStorage:FindFirstChild("Packages"),
			"Packages asset is missing"
		)
		const module = assert(
			packages:FindFirstChild("MicroProfiler"),
			"MicroProfiler package is missing"
		)
		const microProfiler = require(module)
		assert(not state.busy, "MicroProfiler is already capturing in this datamodel")
		setStatus(entry, "recording")
		const client = microProfiler.new(profilerBackend())
		state.busy = true
		const captured, capture = pcall(function()
			return client:CaptureAsync(seconds, frames)
		end)
		const disabled, disableError = pcall(function()
			assert(client:EnableProfiler(false).Accepted, "MicroProfiler rejected disable")
		end)
		const exported, result = pcall(function()
			setStatus(entry, "exporting")
			if not disabled then
				error(tostring(disableError), 0)
			elseif not captured then
				error(tostring(capture), 0)
			end

			return writeExportsAsync(client, capture, side)
		end)
		const destroyed, destroyError = pcall(function()
			client:Destroy()
		end)
		state.busy = false
		if not destroyed then
			error(tostring(destroyError), 0)
		elseif not exported then
			error(tostring(result), 0)
		end

		if entry.folder then
			publishAsync(entry.folder, result)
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
			setAttribute(entry.folder, ERROR_ATTRIBUTE, entry.error)
		end
		setStatus(entry, "failed")
	end
end

return table.freeze(m)
