--!strict

local CaptureDecoder = require(script.CaptureDecoder)
local EventDecoder = require(script.EventDecoder)
local HtmlExporter = require(script.HtmlExporter)
local NativeViewerExporter = require(script.NativeViewerExporter)

export type TimelineKind = CaptureDecoder.TimelineKind
export type CommandResponse = CaptureDecoder.CommandResponse
export type CompatibilityInfo = CaptureDecoder.CompatibilityInfo
export type ThreadLogSample = CaptureDecoder.ThreadLogSample
export type FrameEventCoverage = CaptureDecoder.FrameEventCoverage
export type FrameSample = CaptureDecoder.FrameSample
export type TimerDescriptor = CaptureDecoder.TimerDescriptor
export type GroupDescriptor = CaptureDecoder.GroupDescriptor
export type ThreadDescriptor = CaptureDecoder.ThreadDescriptor
export type CounterDescriptor = CaptureDecoder.CounterDescriptor
export type CounterSample = CaptureDecoder.CounterSample
export type CounterSeries = CaptureDecoder.CounterSeries
export type CounterCatalog = CaptureDecoder.CounterCatalog
export type DescriptorCatalog = CaptureDecoder.DescriptorCatalog
export type ScopeStat = CaptureDecoder.ScopeStat
export type FrameAnalysis = CaptureDecoder.FrameAnalysis
export type CaptureResult = CaptureDecoder.CaptureResult
export type HtmlExportOptions = HtmlExporter.HtmlExportOptions
export type PlatformInfo = NativeViewerExporter.PlatformInfo
export type NativeViewerExportOptions = NativeViewerExporter.NativeViewerExportOptions

type MicroProfilerServiceApi = CaptureDecoder.MicroProfilerServiceApi

export type Backend = {
	ProcessCommand: (command: buffer, offset: number, size: number, response: buffer, responseOffset: number, responseSize: number) -> number,
	GetDataSize: (slot: number) -> number,
	GetDataInRange: (slot: number, offset: number, size: number, destination: buffer, destinationOffset: number) -> number,
}

local MicroProfiler = {}
MicroProfiler.__index = MicroProfiler

export type MicroProfiler = typeof(setmetatable({} :: {
	_backend: Backend,
	_destroyed: boolean,
	_captureInProgress: boolean,
}, MicroProfiler))

local COMMAND_PROFILER = 10
local COMMAND_CAPTURE = 20
local COMMAND_UI = 30
local COMMAND_FRAME_LIMIT = 40
local HEADER_SIZE = 32
local RESPONSE_SIZE = HEADER_SIZE + 1

local function assertUsable(self: MicroProfiler): ()
	assert(not self._destroyed, "This profiler has been destroyed")
end

local function requireAccepted(response: CommandResponse): ()
	if not response.Accepted then
		error(string.format("The profiler couldn't run command %d", response.CommandId), 2)
	end
end

local function checkFrameLimit(frameLimit: number): number
	assert(
		frameLimit % 1 == 0 and frameLimit >= 1 and frameLimit <= 256,
		"Choose a whole number of frames between 1 and 256"
	)
	return frameLimit
end

local function sendCommand(self: MicroProfiler, commandId: number, value: number): CommandResponse
	assertUsable(self)
	local payloadSize = if commandId == COMMAND_FRAME_LIMIT then 4 else 1
	local command = buffer.create(HEADER_SIZE + payloadSize)
	buffer.writestring(command, 4, "A0BF")
	buffer.writeu16(command, 8, commandId)
	buffer.writeu16(command, 16, 0x0401)
	buffer.writeu32(command, 20, 1)
	buffer.writeu32(command, 24, payloadSize)
	buffer.writeu32(command, 28, payloadSize)
	if payloadSize == 4 then
		buffer.writeu32(command, HEADER_SIZE, value)
	else
		buffer.writeu8(command, HEADER_SIZE, value)
	end

	local response = buffer.create(RESPONSE_SIZE)
	local bytesWritten = self._backend.ProcessCommand(command, 0, buffer.len(command), response, 0, RESPONSE_SIZE)
	assert(bytesWritten == RESPONSE_SIZE, "The profiler reply was cut short")
	assert(buffer.readstring(response, 4, 4) == "A0BF", "The profiler sent an unrecognized reply")
	assert(buffer.readu16(response, 8) == commandId, "The profiler replied to a different command")
	assert(buffer.readu16(response, 16) == 0x0401, "This profiler version isn't supported")
	assert(buffer.readu8(response, 18) == 1, "Expected a reply from the profiler")
	assert(
		buffer.readu32(response, 24) == 1 and buffer.readu32(response, 28) == 1,
		"The profiler reply has the wrong data size"
	)
	return {
		CommandId = commandId,
		BytesWritten = bytesWritten,
		Accepted = buffer.readu8(response, HEADER_SIZE) ~= 0,
	}
end

local function resolveFrame(frames: { FrameSample }, frameIdentifier: number?): FrameSample?
	if frameIdentifier == nil then
		return frames[#frames]
	end
	for _, frame in frames do
		if frame.FrameId == frameIdentifier or frame.FrameAbsoluteId == frameIdentifier then
			return frame
		end
	end
	return nil
end

function MicroProfiler.new(service: (MicroProfilerServiceApi | Backend)?): MicroProfiler
	local backend: Backend
	if type(service) == "table" then
		backend = service
	else
		local nativeService = service or game:GetService("MicroProfilerService")
		backend = {
			ProcessCommand = function(command: buffer, offset: number, size: number, response: buffer, responseOffset: number, responseSize: number): number
				return nativeService:ProcessCommand(command, offset, size, response, responseOffset, responseSize)
			end,
			GetDataSize = function(slot: number): number
				return nativeService:GetDataSize(slot)
			end,
			GetDataInRange = function(slot: number, offset: number, size: number, destination: buffer, destinationOffset: number): number
				return nativeService:GetDataInRange(slot, offset, size, destination, destinationOffset)
			end,
		}
	end
	return setmetatable({
		_backend = backend,
		_destroyed = false,
		_captureInProgress = false,
	}, MicroProfiler)
end

function MicroProfiler.GetCompatibility(self: MicroProfiler): CompatibilityInfo
	assertUsable(self)
	local response = buffer.create(20)
	local bytesWritten = self._backend.ProcessCommand(buffer.create(4), 0, 0, response, 0, 20)
	assert(bytesWritten == 20, "Couldn't check the profiler version")
	local words = table.create(4) :: { number }
	for index = 0, 3 do
		words[index + 1] = buffer.readu32(response, index * 4)
	end
	return {
		BytesWritten = bytesWritten,
		VersionWords = words,
		BackendStatusWord = buffer.readu32(response, 16),
	}
end

function MicroProfiler.EnableProfiler(self: MicroProfiler, enabled: boolean): CommandResponse
	return sendCommand(self, COMMAND_PROFILER, if enabled then 1 else 0)
end

function MicroProfiler.EnableCapture(self: MicroProfiler, enabled: boolean): CommandResponse
	return sendCommand(self, COMMAND_CAPTURE, if enabled then 1 else 0)
end

function MicroProfiler.ShowUI(self: MicroProfiler, visible: boolean): CommandResponse
	return sendCommand(self, COMMAND_UI, if visible then 1 else 0)
end

function MicroProfiler.SetFrameLimit(self: MicroProfiler, frameLimit: number): CommandResponse
	return sendCommand(self, COMMAND_FRAME_LIMIT, checkFrameLimit(frameLimit))
end

function MicroProfiler.ReadDataSlot(self: MicroProfiler, slotId: number?): buffer
	assertUsable(self)
	local selectedSlot = slotId or 0
	assert(
		selectedSlot == math.floor(selectedSlot) and selectedSlot >= 0 and selectedSlot < math.huge,
		"Choose a data slot using a whole number, starting at 0"
	)
	local size = self._backend.GetDataSize(selectedSlot)
	assert(size >= 0, "Couldn't read the size of the profiler data")
	local data = buffer.create(size)
	if size > 0 then
		local copied = self._backend.GetDataInRange(selectedSlot, 0, size, data, 0)
		if copied ~= size then
			error(string.format("Only read %d of %d bytes from the profiler", copied, size), 2)
		end
	end
	return data
end

function MicroProfiler.CaptureAsync(self: MicroProfiler, durationSeconds: number, frameLimit: number?): CaptureResult
	assertUsable(self)
	assert(not self._captureInProgress, "Wait for the current capture to finish")
	assert(durationSeconds > 0 and durationSeconds < math.huge, "Choose a capture duration greater than 0 and less than infinity")

	local limit = checkFrameLimit(frameLimit or 256)

	self._captureInProgress = true
	local recording = false

	local success, result = pcall(function(): CaptureResult
		requireAccepted(self:EnableProfiler(true))
		requireAccepted(self:EnableCapture(false))

		local resetFrameLimit = if limit == 1 then 2 else 1
		requireAccepted(self:SetFrameLimit(resetFrameLimit))
		requireAccepted(self:SetFrameLimit(limit))

		local baselineData = self:ReadDataSlot(0)
		local baselineFrames = CaptureDecoder.ParseFrames(baselineData)
		local baselineAbsoluteId = if #baselineFrames > 0
			then baselineFrames[#baselineFrames].FrameAbsoluteId
			else 0

		local startResponse = self:EnableCapture(true)
		requireAccepted(startResponse)
		recording = true

		local startClock = os.clock()
		task.wait(durationSeconds)
		local actualDuration = os.clock() - startClock
		assertUsable(self)

		local stopResponse = self:EnableCapture(false)
		requireAccepted(stopResponse)
		recording = false

		local data = self:ReadDataSlot(0)
		local decodedFrames, tickToMsCpu, tickToMsGpu =
			CaptureDecoder.ParseFrames(data, baselineAbsoluteId)
		local frames = CaptureDecoder.SelectLatestFrameRun(decodedFrames, limit)
		local descriptors = CaptureDecoder.ParseDescriptors(data)
		local counters = CaptureDecoder.ParseCounters(data, frames)
		local detailedFrames, eventDataByLocator, eventCoverageByFrameAbsoluteId =
			EventDecoder.SelectDetailedFrames(data, frames, descriptors)

		local eventByteCount = 0
		for _, entries in eventDataByLocator do
			if entries then
				eventByteCount += buffer.len(entries)
			end
		end

		return {
			RequestedDurationSeconds = durationSeconds,
			ActualDurationSeconds = actualDuration,
			FrameLimit = limit,
			SlotId = 0,
			ByteCount = buffer.len(data),
			EventByteCount = eventByteCount,
			Data = data,
			EventDataByLocator = eventDataByLocator,
			EventCoverageByFrameAbsoluteId = eventCoverageByFrameAbsoluteId,
			TickToMsCpu = tickToMsCpu,
			TickToMsGpu = tickToMsGpu,
			BaselineFrameAbsoluteId = baselineAbsoluteId,
			Frames = frames,
			DetailedFrames = detailedFrames,
			Descriptors = descriptors,
			Counters = counters,
			StartResponse = startResponse,
			StopResponse = stopResponse,
		}
	end)

	if recording then
		pcall(function(): ()
			self:EnableCapture(false)
		end)
	end
	self._captureInProgress = false

	if not success then
		error(tostring(result), 2)
	end

	return result
end

function MicroProfiler.GetFrame(self: MicroProfiler, capture: CaptureResult, frameIdentifier: number?): FrameSample?
	assertUsable(self)
	return resolveFrame(capture.Frames, frameIdentifier)
end

function MicroProfiler.AnalyzeFrame(self: MicroProfiler, capture: CaptureResult, frameIdentifier: number?): FrameAnalysis
	assertUsable(self)
	local frame = resolveFrame(capture.DetailedFrames, frameIdentifier)
	assert(frame ~= nil, "No event data for this frame; choose one from capture.DetailedFrames")
	return EventDecoder.AnalyzeFrame(capture, frame)
end

function MicroProfiler.ExportHtml(self: MicroProfiler, capture: CaptureResult, options: HtmlExportOptions?): string
	assertUsable(self)
	return HtmlExporter.Export(capture, options)
end

function MicroProfiler.ExportRobloxViewerData(self: MicroProfiler, capture: CaptureResult, options: NativeViewerExportOptions?): string
	assertUsable(self)
	return NativeViewerExporter.Export(capture, options)
end

function MicroProfiler.Destroy(self: MicroProfiler): ()
	if self._destroyed then
		return
	end
	if self._captureInProgress then
		pcall(function(): ()
			self:EnableCapture(false)
		end)
	end
	self._captureInProgress = false
	self._destroyed = true
end

MicroProfiler.ParseDescriptors = CaptureDecoder.ParseDescriptors
MicroProfiler.ParseFrames = CaptureDecoder.ParseFrames
MicroProfiler.ParseCounters = CaptureDecoder.ParseCounters

return table.freeze(MicroProfiler)
