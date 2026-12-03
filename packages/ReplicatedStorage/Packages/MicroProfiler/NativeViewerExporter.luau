--!strict

local GuiService = game:GetService("GuiService")
local HttpService = game:GetService("HttpService")
local RunService = game:GetService("RunService")
local UserInputService = game:GetService("UserInputService")

local CaptureDecoder = require(script.Parent.CaptureDecoder)

type MobileFormFactor = "Phone" | "Tablet"

export type PlatformInfo = {
	Build: string?,
	Version: string?,
	Configuration: string?,
	Platform: string?,
	MobileFormFactor: MobileFormFactor?,
	DeviceName: string?,
	OS: string?,
	CpuMake: string?,
	CpuTimerFrequencyGHz: number?,
	LikelyCpuModels: string?,
	CoreCount: string?,
	PhysicalCoreCount: number?,
	WorkerCount: number?,
	ObservedSleepLaneCount: number?,
	SystemMemoryMB: number?,
	GpuMake: string?,
	DeviceManufacturer: string?,
	GpuName: string?,
	GpuDriver: string?,
	FeatureLevel: string?,
	ShadingLanguage: string?,
	VideoMemoryMB: number?,
	Technology: string?,
	DisplaySize: string?,
	DrawSize: string?,
	ScreenDpiScale: number?,
	QualityLevel: string?,
}

type CaptureResult = CaptureDecoder.CaptureResult
type FrameSample = CaptureDecoder.FrameSample
type ThreadDescriptor = CaptureDecoder.ThreadDescriptor
type ThreadLogSample = CaptureDecoder.ThreadLogSample
type TimerDescriptor = CaptureDecoder.TimerDescriptor

export type NativeViewerExportOptions = {
	DumpHost: string?,
	UtcCaptureTime: number?,
	PlaceId: number?,
	PlatformInfo: PlatformInfo?,
	IncludeTimingOnlyFrames: boolean?,
	MaximumFrames: number?,
}

type ViewerFrame = {
	Id: number,
	FrameStart: number,
	FrameEnd: number,
	FrameStartGpu: number,
	FrameEndGpu: number,
	Times: { { number } },
	Types: { { number } },
	TimerIds: { { number } },
	Labels: { { string } },
	Paused: boolean,
	Incomplete: boolean,
	GpuIncomplete: boolean,
	GpuTimeMilliseconds: number,
}


type ViewerGroup = {
	Id: number,
	Name: string,
	Category: number,
	TimerCount: number,
	IsGpu: number,
	Color: string,
}

type ViewerTimer = {
	Id: number,
	Name: string,
	GroupId: number,
	Color: string,
	DarkColor: string,
}

type ViewerThread = {
	Id: number,
	Name: string,
	BufferSize: number,
	IsGpu: boolean,
}

type ViewerCounter = {
	Id: number,
	Parent: number,
	Sibling: number,
	FirstChild: number,
	Level: number,
	Name: string,
	Value: number,
	MinimumValue: number,
	MaximumValue: number,
	Formatted: string,
	Limit: number,
	FormattedLimit: string,
	Format: number,
	CounterPercent: number,
	BoxPercent: number,
	HistoryData: { number },
}

export type ViewerCaptureData = {
	Format: string,
	DumpHost: string,
	DumpUtcCaptureTime: number,
	AggregateFrameCount: number,
	AggregateTimeMilliseconds: number,
	PlaceId: number,
	TickToTimeScale: number,
	PlatformInfo: PlatformInfo,
	Groups: { ViewerGroup },
	Timers: { ViewerTimer },
	Threads: { ViewerThread },
	Counters: { ViewerCounter },
	Frames: { ViewerFrame },
}

type DecodeContext = {
	cpuBaseTick: number,
	gpuBaseTick: number,
	tickToMsCpu: number,
	tickToMsGpu: number,
	threadIndicesById: { [number]: number },
	timerIds: { number },
	timerIndicesById: { [number]: number },
}

local format = "RobloxMicroProfiler.InitData.v1"
local uint32Scale = 2 ^ 32
local timestampModulus = 2 ^ 48
local logEntrySize = 8
local timerIdMask = 0x1FFF
local eventTypeExit = 0
local eventTypeEnter = 1
local eventTypeGpuCorrelation = 4
local gpuBoundaryEpsilonMilliseconds = 1e-3
local defaultColor = 0x6B7280
local sleepTimerName = "Sleep"
local lineSeparator = utf8.char(0x2028)
local paragraphSeparator = utf8.char(0x2029)

local NativeViewerExporter = {
	Format = format,
}

local function formatViewportSize(size: Vector2, suffix: string): string
	return string.format("%d x %d %s", math.floor(size.X + 0.5), math.floor(size.Y + 0.5), suffix)
end

local function resolveConfiguration(): string
	if RunService:IsStudio() then
		return if RunService:IsClient() then "Studio Client" else "Studio Server"
	end
	return if RunService:IsClient() then "Client" else "Server"
end

local function resolvePlatform(viewportSize: Vector2?): (string, MobileFormFactor?)
	if RunService:IsServer() then
		return "Roblox Server", nil
	end
	if UserInputService.VREnabled then
		return "VR", nil
	end
	if GuiService:IsTenFootInterface() and UserInputService.GamepadEnabled then
		return "Console", nil
	end
	if UserInputService.TouchEnabled and not UserInputService.MouseEnabled and not UserInputService.KeyboardEnabled then
		local mobileFormFactor: MobileFormFactor? = nil
		if viewportSize ~= nil then
			mobileFormFactor = if viewportSize.Y <= 370 then "Phone" else "Tablet"
		end
		return "Mobile", mobileFormFactor
	end
	if UserInputService.KeyboardEnabled and UserInputService.MouseEnabled then
		return "Desktop", nil
	end
	return "Unknown", nil
end

local function resolveViewportSize(): Vector2?
	if not RunService:IsClient() then
		return nil
	end
	local camera = workspace.CurrentCamera
	if camera == nil or camera.ViewportSize.X <= 1 or camera.ViewportSize.Y <= 1 then
		return nil
	end
	return camera.ViewportSize
end

local function resolveQualityLevel(): string?
	if not RunService:IsClient() then
		return nil
	end
	local success, qualityLevel = pcall(function(): string
		return UserSettings():GetService("UserGameSettings").SavedQualityLevel.Name
	end)
	return if success then qualityLevel else nil
end

local function collectPlatformInfo(): PlatformInfo
	local viewportSize = resolveViewportSize()
	local platform: string, mobileFormFactor: MobileFormFactor? = resolvePlatform(viewportSize)
	return {
		Build = version(),
		Version = string.format("Place version %d", game.PlaceVersion),
		Configuration = resolveConfiguration(),
		Platform = platform,
		MobileFormFactor = mobileFormFactor,
		DisplaySize = if viewportSize then formatViewportSize(viewportSize, "UI (safe viewport)") else nil,
		DrawSize = if viewportSize then formatViewportSize(viewportSize, "UI (capture viewport)") else nil,
		QualityLevel = resolveQualityLevel(),
	}
end

local function trim(value: string): string
	return string.match(value, "^%s*(.-)%s*$") or value
end

local function isWorkerThread(thread: ViewerThread): boolean
	return not thread.IsGpu and string.match(trim(thread.Name), "^RBX Worker%s+[%w]+$") ~= nil
end

local function countWorkerThreads(threads: { ViewerThread }): number
	local seenThreadIds: { [number]: boolean } = {}
	local workerCount = 0
	for _, thread in threads do
		if isWorkerThread(thread) and not seenThreadIds[thread.Id] then
			seenThreadIds[thread.Id] = true
			workerCount += 1
		end
	end
	return workerCount
end

local function countObservedSleepLanes(frames: { ViewerFrame }, threads: { ViewerThread }, timers: { ViewerTimer }): number?
	local sleepTimerIds: { [number]: boolean } = {}
	for _, timer in timers do
		if timer.Name == sleepTimerName then
			sleepTimerIds[timer.Id] = true
		end
	end
	if next(sleepTimerIds) == nil then
		return nil
	end

	local sleepingThreadIds: { [number]: boolean } = {}
	local sleepLaneCount = 0
	for _, frame in frames do
		for threadIndex, thread in threads do
			if thread.IsGpu or sleepingThreadIds[thread.Id] then
				continue
			end
			for _, timerId in frame.TimerIds[threadIndex] do
				if sleepTimerIds[timerId] then
					sleepingThreadIds[thread.Id] = true
					sleepLaneCount += 1
					break
				end
			end
		end
	end
	return if sleepLaneCount > 0 then sleepLaneCount else nil
end

local function resolvePhysicalCoreCount(info: PlatformInfo): number?
	local explicitPhysicalCoreCount = info.PhysicalCoreCount
	if explicitPhysicalCoreCount ~= nil then
		return if explicitPhysicalCoreCount >= 1 and explicitPhysicalCoreCount <= 512 and explicitPhysicalCoreCount == math.floor(explicitPhysicalCoreCount) then explicitPhysicalCoreCount else nil
	end

	local nativeCoreCount = info.CoreCount
	if nativeCoreCount == nil then
		return nil
	end
	local logicalText, physicalText = string.match(nativeCoreCount, "^%s*(%d+)%s*%(%s*(%d+)%s*%)%s*$")
	if logicalText == nil or physicalText == nil then
		return nil
	end
	local logicalProcessorCount = tonumber(logicalText)
	local physicalCoreCount = tonumber(physicalText)
	if logicalProcessorCount == nil or physicalCoreCount == nil or physicalCoreCount < 1 or physicalCoreCount > 512 or logicalProcessorCount < physicalCoreCount or logicalProcessorCount > 1024 then
		return nil
	end
	return physicalCoreCount
end

local function buildPlatformInfo(capture: CaptureResult, threads: { ViewerThread }, timers: { ViewerTimer }, frames: { ViewerFrame }, selectedPlatformInfo: PlatformInfo?): PlatformInfo
	local info = table.clone(selectedPlatformInfo or collectPlatformInfo())
	local workerCount = countWorkerThreads(threads)
	info.CpuTimerFrequencyGHz = math.round(1e-6 / capture.TickToMsCpu * 1000) / 1000
	info.WorkerCount = workerCount
	info.ObservedSleepLaneCount = countObservedSleepLanes(frames, threads, timers)
	info.PhysicalCoreCount = resolvePhysicalCoreCount(info)

	info.LikelyCpuModels = nil

	return info
end

local function unwrapTimestamp(rawTimestamp: number, referenceTick: number): number
	local turns = math.floor((referenceTick - rawTimestamp) / timestampModulus + 0.5)
	return rawTimestamp + turns * timestampModulus
end

local function formatColor(color: number): string
	return string.format("#%06X", bit32.band(color, 0xFFFFFF))
end

local function darkenColor(color: number): string
	local red = bit32.rshift(color, 16)
	local green = bit32.band(bit32.rshift(color, 8), 0xFF)
	local blue = bit32.band(color, 0xFF)
	local dark = bit32.lshift(math.floor(red * 0.55), 16)
		+ bit32.lshift(math.floor(green * 0.55), 8)
		+ math.floor(blue * 0.55)
	return formatColor(dark)
end

local function escapeJsonForScript(value: ViewerCaptureData): string
	local encoded = HttpService:JSONEncode(value)
	if string.find(encoded, "<", 1, true) then
		encoded = string.gsub(encoded, "<", "\\u003C")
	end
	if string.find(encoded, lineSeparator, 1, true) then
		encoded = string.gsub(encoded, lineSeparator, "\\u2028")
	end
	if string.find(encoded, paragraphSeparator, 1, true) then
		encoded = string.gsub(encoded, paragraphSeparator, "\\u2029")
	end
	return encoded
end

local function appendThread(threads: { ViewerThread }, threadIndicesById: { [number]: number }, descriptor: ThreadDescriptor): ()
	if threadIndicesById[descriptor.ThreadId] ~= nil then
		return
	end
	threads[#threads + 1] = {
		Id = descriptor.ThreadId,
		Name = descriptor.Name,
		BufferSize = math.max(0, descriptor.BufferSize),
		IsGpu = descriptor.IsGpu,
	}
	threadIndicesById[descriptor.ThreadId] = #threads - 1
end

local function buildThreads(capture: CaptureResult, sourceFrames: { FrameSample }): ({ ViewerThread }, { [number]: number })
	local threads = table.create(#capture.Descriptors.Threads) :: { ViewerThread }
	local threadIndicesById: { [number]: number } = {}

	for _, descriptor in capture.Descriptors.Threads do
		if descriptor.IsGpu then
			appendThread(threads, threadIndicesById, descriptor)
		end
	end
	for _, descriptor in capture.Descriptors.Threads do
		if not descriptor.IsGpu then
			appendThread(threads, threadIndicesById, descriptor)
		end
	end

	local missingThreadIds: { number } = {}
	local missingThreadIdsSeen: { [number]: boolean } = {}
	for _, frame in sourceFrames do
		for _, threadLog in frame.ThreadLogs do
			if threadIndicesById[threadLog.ThreadId] == nil and not missingThreadIdsSeen[threadLog.ThreadId] then
				missingThreadIdsSeen[threadLog.ThreadId] = true
				missingThreadIds[#missingThreadIds + 1] = threadLog.ThreadId
			end
		end
	end
	table.sort(missingThreadIds)

	for _, threadId in missingThreadIds do
		threads[#threads + 1] = {
			Id = threadId,
			Name = string.format("Thread #%d", threadId),
			BufferSize = 0,
			IsGpu = false,
		}
		threadIndicesById[threadId] = #threads - 1
	end

	if #threads == 0 then
		threads[1] = {
			Id = 0,
			Name = "Thread",
			BufferSize = 0,
			IsGpu = false,
		}
		threadIndicesById[0] = 0
	end
	return threads, threadIndicesById
end

local function resolveGpuBaseTickCandidate(capture: CaptureResult, frame: FrameSample, cpuBaseTick: number): number?
	if not frame.HasGpuTiming then
		return nil
	end

	for _, threadLog in frame.ThreadLogs do
		local descriptor = capture.Descriptors.ThreadsById[threadLog.ThreadId]
		if descriptor == nil or not descriptor.IsGpu or threadLog.IsRemoved or threadLog.LogEntriesNum < 2 then
			continue
		end

		local entries = capture.EventDataByLocator[threadLog.LogStartLocator]
		if entries == nil then
			continue
		end

		local maximumEntryCount = math.min(threadLog.LogEntriesNum, math.floor(buffer.len(entries) / logEntrySize))
		local pendingMarkerTimestamp: number? = nil
		for entryIndex = 0, maximumEntryCount - 1 do
			local byteOffset = entryIndex * logEntrySize
			local low = buffer.readu32(entries, byteOffset)
			local high = buffer.readu32(entries, byteOffset + 4)
			local eventType = bit32.rshift(high, 29)
			local rawTimestamp = low + bit32.band(high, 0xFFFF) * uint32Scale

			if eventType == eventTypeEnter or eventType == eventTypeExit then
				local nativeId = bit32.band(bit32.rshift(high, 16), timerIdMask)
				pendingMarkerTimestamp = if nativeId ~= 0 then rawTimestamp else nil
			elseif eventType == eventTypeGpuCorrelation and pendingMarkerTimestamp ~= nil then
				local markerTimestamp = unwrapTimestamp(pendingMarkerTimestamp, frame.TickStartGpu)
				local correlationTimestamp = unwrapTimestamp(rawTimestamp, frame.TickStartCpu)
				return markerTimestamp
					- ((correlationTimestamp - cpuBaseTick) * capture.TickToMsCpu) / capture.TickToMsGpu
			else
				pendingMarkerTimestamp = nil
			end
		end
	end
	return nil
end

local function resolveGpuBaseTick(capture: CaptureResult, sourceFrames: { FrameSample }, cpuBaseTick: number): number
	local candidates = table.create(#sourceFrames) :: { number }
	for _, frame in sourceFrames do
		local candidate = resolveGpuBaseTickCandidate(capture, frame, cpuBaseTick)
		if candidate ~= nil then
			candidates[#candidates + 1] = candidate
		end
	end

	if #candidates > 0 then
		table.sort(candidates)
		return candidates[math.ceil(#candidates / 2)]
	end

	for _, frame in sourceFrames do
		if frame.HasGpuTiming then
			local cpuOffsetMilliseconds = (frame.TickStartCpu - cpuBaseTick) * capture.TickToMsCpu
			return frame.TickStartGpu - cpuOffsetMilliseconds / capture.TickToMsGpu
		end
	end
	return 0
end

local function decodeEvents(entries: buffer?, entryCount: number, isGpu: boolean, frame: FrameSample, context: DecodeContext): ({ number }, { number }, { number }, boolean)
	if entries == nil then
		return {}, {}, {}, isGpu
	end

	local maximumEntryCount = math.min(entryCount, math.floor(buffer.len(entries) / logEntrySize))
	local times = table.create(maximumEntryCount) :: { number }
	local eventTypes = table.create(maximumEntryCount) :: { number }
	local timerIds = table.create(maximumEntryCount) :: { number }
	local outputCount = 0
	local hasPendingGpuCorrelation = false
	local referenceTick = if isGpu then frame.TickStartGpu else frame.TickStartCpu
	local baseTick = if isGpu then context.gpuBaseTick else context.cpuBaseTick
	local tickToMilliseconds = if isGpu then context.tickToMsGpu else context.tickToMsCpu
	local gpuStack: { number }? = if isGpu then {} else nil
	local previousTick = -math.huge
	local tolerance = gpuBoundaryEpsilonMilliseconds / tickToMilliseconds
	if isGpu and maximumEntryCount < entryCount then
		return {}, {}, {}, true
	end

	for entryIndex = 0, maximumEntryCount - 1 do
		local byteOffset = entryIndex * logEntrySize
		local low = buffer.readu32(entries, byteOffset)
		local high = buffer.readu32(entries, byteOffset + 4)
		local eventType = bit32.rshift(high, 29)
		local nativeId = bit32.band(bit32.rshift(high, 16), timerIdMask)
		local rawTimestamp = low + bit32.band(high, 0xFFFF) * uint32Scale

		if eventType == eventTypeEnter or eventType == eventTypeExit then
			hasPendingGpuCorrelation = false
			if nativeId == 0 then
				continue
			end

			local viewerTimerId = context.timerIndicesById[nativeId]
			if viewerTimerId == nil then
				viewerTimerId = #context.timerIds
				context.timerIds[viewerTimerId + 1] = nativeId
				context.timerIndicesById[nativeId] = viewerTimerId
			end
			local timestamp = unwrapTimestamp(rawTimestamp, referenceTick)
			if gpuStack then
				if timestamp < previousTick or timestamp < frame.TickStartGpu - tolerance or timestamp > frame.TickEndGpu + tolerance then
					return {}, {}, {}, true
				end
				previousTick = timestamp
				if eventType == eventTypeEnter then
					gpuStack[#gpuStack + 1] = nativeId
				elseif table.remove(gpuStack) ~= nativeId then
					return {}, {}, {}, true
				end
			end
			outputCount += 1
			times[outputCount] = (timestamp - baseTick) * tickToMilliseconds
			eventTypes[outputCount] = eventType
			timerIds[outputCount] = viewerTimerId
			hasPendingGpuCorrelation = isGpu
			continue
		end

		if isGpu and eventType == eventTypeGpuCorrelation and hasPendingGpuCorrelation then
			hasPendingGpuCorrelation = false
			local viewerThreadIndex = context.threadIndicesById[nativeId]
			if viewerThreadIndex == nil then
				continue
			end

			local timestamp = unwrapTimestamp(rawTimestamp, frame.TickStartCpu)
			outputCount += 1
			times[outputCount] = (timestamp - context.cpuBaseTick) * context.tickToMsCpu
			eventTypes[outputCount] = eventTypeGpuCorrelation
			timerIds[outputCount] = viewerThreadIndex
			continue
		end

		hasPendingGpuCorrelation = false
	end

	if gpuStack and #gpuStack > 0 then
		return {}, {}, {}, true
	end
	return times, eventTypes, timerIds, false
end

local function buildFrames(capture: CaptureResult, sourceFrames: { FrameSample }, threads: { ViewerThread }, threadIndicesById: { [number]: number }, cpuBaseTick: number, gpuBaseTick: number): ({ ViewerFrame }, { number })
	local frames = table.create(#sourceFrames) :: { ViewerFrame }
	local nativeTimerIds = table.create(#capture.Descriptors.Timers) :: { number }
	local timerIndicesById: { [number]: number } = {}
	for _, timer in capture.Descriptors.Timers do
		if timerIndicesById[timer.TimerId] == nil then
			timerIndicesById[timer.TimerId] = #nativeTimerIds
			nativeTimerIds[#nativeTimerIds + 1] = timer.TimerId
		end
	end
	local context: DecodeContext = {
		cpuBaseTick = cpuBaseTick,
		gpuBaseTick = gpuBaseTick,
		tickToMsCpu = capture.TickToMsCpu,
		tickToMsGpu = capture.TickToMsGpu,
		threadIndicesById = threadIndicesById,
		timerIds = nativeTimerIds,
		timerIndicesById = timerIndicesById,
	}

	for _, frame in sourceFrames do
		local logsByThreadId: { [number]: ThreadLogSample } = {}
		for _, threadLog in frame.ThreadLogs do
			logsByThreadId[threadLog.ThreadId] = threadLog
		end

		local times = table.create(#threads) :: { { number } }
		local eventTypes = table.create(#threads) :: { { number } }
		local timerIds = table.create(#threads) :: { { number } }
		local labels = table.create(#threads) :: { { string } }
		local gpuIncomplete = not frame.HasGpuTiming

		for threadIndex, thread in threads do
			local threadLog = logsByThreadId[thread.Id]
			if threadLog == nil or threadLog.IsRemoved or threadLog.LogEntriesNum == 0 or (thread.IsGpu and not frame.HasGpuTiming) then
				times[threadIndex], eventTypes[threadIndex], timerIds[threadIndex] = {}, {}, {}
				gpuIncomplete = gpuIncomplete or (thread.IsGpu and threadLog ~= nil and threadLog.IsRemoved)
			else
				local entries = capture.EventDataByLocator[threadLog.LogStartLocator]
				local invalidGpuLog: boolean
				times[threadIndex], eventTypes[threadIndex], timerIds[threadIndex], invalidGpuLog =
					decodeEvents(entries, threadLog.LogEntriesNum, thread.IsGpu, frame, context)
				gpuIncomplete = gpuIncomplete or invalidGpuLog
			end
			labels[threadIndex] = {}
		end

		local frameStartGpu = 0
		local frameEndGpu = 0
		if frame.HasGpuTiming then
			frameStartGpu = (frame.TickStartGpu - gpuBaseTick) * capture.TickToMsGpu
			frameEndGpu = (frame.TickEndGpu - gpuBaseTick) * capture.TickToMsGpu
		end

		frames[#frames + 1] = {
			Id = frame.FrameId,
			FrameStart = (frame.TickStartCpu - cpuBaseTick) * capture.TickToMsCpu,
			FrameEnd = (frame.TickEndCpu - cpuBaseTick) * capture.TickToMsCpu,
			FrameStartGpu = frameStartGpu,
			FrameEndGpu = frameEndGpu,
			Times = times,
			Types = eventTypes,
			TimerIds = timerIds,
			Labels = labels,
			Paused = frame.IsPaused,
			Incomplete = frame.IsIncomplete or gpuIncomplete,
			GpuIncomplete = gpuIncomplete,
			GpuTimeMilliseconds = frame.DurationGpuMilliseconds or 0,
		}
	end
	return frames, nativeTimerIds
end


local function buildTimers(capture: CaptureResult, timerIds: { number }): ({ ViewerTimer }, { [number]: number }, number)
	local timers = table.create(#timerIds) :: { ViewerTimer }
	local timerCountsByGroupId: { [number]: number } = {}
	local maximumGroupId = 0

	for index, timerId in timerIds do
		local descriptor: TimerDescriptor? = capture.Descriptors.TimersById[timerId]
		local groupId = if descriptor then math.max(0, descriptor.GroupId - 1) else 0
		local color = if descriptor then descriptor.Color else defaultColor
		local name = if descriptor then descriptor.Name else string.format("Timer #%d", timerId)
		if string.sub(name, 1, 1) == "$" then
			name = string.sub(name, 2)
		end
		maximumGroupId = math.max(maximumGroupId, groupId)
		timerCountsByGroupId[groupId] = (timerCountsByGroupId[groupId] or 0) + 1
		timers[index] = {
			Id = index - 1,
			Name = name,
			GroupId = groupId,
			Color = formatColor(color),
			DarkColor = darkenColor(color),
		}
	end
	return timers, timerCountsByGroupId, maximumGroupId
end

local function buildGroups(capture: CaptureResult, timerCountsByGroupId: { [number]: number }, maximumTimerGroupId: number): { ViewerGroup }
	local maximumGroupId = maximumTimerGroupId
	for _, descriptor in capture.Descriptors.Groups do
		maximumGroupId = math.max(maximumGroupId, descriptor.GroupId - 1)
	end

	local groups = table.create(maximumGroupId + 1) :: { ViewerGroup }
	for groupId = 0, maximumGroupId do
		local descriptor = capture.Descriptors.GroupsById[groupId + 1]
		groups[groupId + 1] = {
			Id = groupId,
			Name = if descriptor then descriptor.Name else if groupId == 0 then "Unknown" else string.format("Group #%d", groupId),
			Category = 0,
			TimerCount = timerCountsByGroupId[groupId] or 0,
			IsGpu = if descriptor and descriptor.IsGpu then 1 else 0,
			Color = formatColor(if descriptor then descriptor.Color else defaultColor),
		}
	end
	return groups
end

local function formatCounterValue(value: number): string
	if value ~= value or value == math.huge or value == -math.huge then
		return "?"
	end

	local isNegative = value < 0
	local digits = string.format("%.0f", math.floor(math.abs(value)))
	local firstGroupSize = #digits % 3
	if firstGroupSize == 0 then
		firstGroupSize = 3
	end

	local groups: { string } = { string.sub(digits, 1, firstGroupSize) }
	for offset = firstGroupSize + 1, #digits, 3 do
		groups[#groups + 1] = string.sub(digits, offset, offset + 2)
	end
	return (if isNegative then "-" else "") .. table.concat(groups, ".")
end

local function buildCounters(capture: CaptureResult, sourceFrames: { FrameSample }): { ViewerCounter }
	local counters = table.create(#capture.Counters.Counters) :: { ViewerCounter }
	for _, descriptor in capture.Counters.Counters do
		local series = capture.Counters.SeriesById[descriptor.CounterId]
		local valuesByFrameId: { [number]: number } = {}
		if series ~= nil then
			for _, sample in series.Samples do
				valuesByFrameId[sample.FrameId] = sample.Value
			end
		end

		local values = table.create(#sourceFrames) :: { number }
		local previousValue = 0
		local minimumValue = math.huge
		local maximumValue = -math.huge
		for frameIndex, frame in sourceFrames do
			local value = valuesByFrameId[frame.FrameId]
			if value == nil then
				value = previousValue
			end
			previousValue = value
			values[frameIndex] = value
			minimumValue = math.min(minimumValue, value)
			maximumValue = math.max(maximumValue, value)
		end

		if #values == 0 then
			minimumValue = 0
			maximumValue = 0
		end

		local currentValue = if #values > 0 then values[#values] else 0
		for valueIndex, value in values do
			values[valueIndex] = value - minimumValue
		end

		local viewerMaximumValue = maximumValue
		local historyOffset = if minimumValue < 0 then -minimumValue else 0
		if viewerMaximumValue + historyOffset == 0 then
			viewerMaximumValue += 1
		end

		counters[#counters + 1] = {
			Id = descriptor.CounterId - 1,
			Parent = descriptor.ParentId - 1,
			Sibling = descriptor.SiblingId - 1,
			FirstChild = descriptor.FirstChildId - 1,
			Level = descriptor.Level,
			Name = descriptor.Name,
			Value = currentValue,
			MinimumValue = minimumValue,
			MaximumValue = viewerMaximumValue,
			Formatted = formatCounterValue(currentValue),
			Limit = 0,
			FormattedLimit = "",
			Format = 0,
			CounterPercent = 0,
			BoxPercent = 0,
			HistoryData = values,
		}
	end
	return counters
end

local function resolveAggregateTimeMilliseconds(frames: { ViewerFrame }): number
	if #frames == 0 then
		return 0
	end
	return math.max(0, frames[#frames].FrameEnd - frames[1].FrameStart)
end

local initFunctionPrefix = [[function InitDataImpl() {
	var CaptureData = ]]
local initFunctionSuffix = [=[;
	window.DumpHost = CaptureData.DumpHost;
	window.DumpUtcCaptureTime = CaptureData.DumpUtcCaptureTime;
	window.AggregateInfo = {
		EmptyFrameCount: 0,
		EmptyFrames: [],
		Frames: CaptureData.AggregateFrameCount,
		Time: CaptureData.AggregateTimeMilliseconds
	};
	var CapturePlatformInfo = CaptureData.PlatformInfo || {};
	window.PlatformInfo = JSON.stringify(CapturePlatformInfo);
	window.GeneralInfo = {
		PlaceId: CaptureData.PlaceId,
		ContextLabel: CaptureData.DumpHost,
		"Incomplete GPU Frames": CaptureData.Frames.filter(function(Frame) { return Frame.GpuIncomplete; }).length
	};
	if (typeof CapturePlatformInfo.CpuTimerFrequencyGHz === "number") {
		window.GeneralInfo["CPU Base Clock Estimate"] = (Math.ceil(CapturePlatformInfo.CpuTimerFrequencyGHz * 10) / 10).toFixed(1) + " GHz";
	}
	if (typeof CapturePlatformInfo.LikelyCpuModels === "string") {
		window.GeneralInfo["Possible CPU Matches"] = CapturePlatformInfo.LikelyCpuModels;
	}
	if (typeof CapturePlatformInfo.PhysicalCoreCount === "number") {
		window.GeneralInfo["Physical CPU Cores"] = CapturePlatformInfo.PhysicalCoreCount;
	}
	if (typeof CapturePlatformInfo.WorkerCount === "number") {
		window.GeneralInfo["Roblox Scheduler Workers"] = CapturePlatformInfo.WorkerCount;
	}
	if (typeof CapturePlatformInfo.ObservedSleepLaneCount === "number") {
		window.GeneralInfo["Observed Sleep Lanes"] = CapturePlatformInfo.ObservedSleepLaneCount;
	}
	window.CategoryInfo = ["default"];
	window.GroupInfo = CaptureData.Groups.map(function(Group) {
		return MakeGroup(Group.Id, Group.Name, Group.Category, Group.TimerCount, Group.IsGpu, 0, 0, 0, Group.Color);
	});
	window.TimerInfo = CaptureData.Timers.map(function(Timer) {
		return MakeTimer(Timer.Id, Timer.Name, Timer.GroupId, Timer.Color, Timer.DarkColor, 0, 0, 0, 0, 0, 0, 0, 0, [], [], []);
	});
	window.ThreadNames = CaptureData.Threads.map(function(Thread) { return Thread.Name; });
	window.ThreadIds = CaptureData.Threads.map(function(Thread) { return Thread.Id; });
	window.ThreadGpu = CaptureData.Threads.map(function(Thread) { return Thread.IsGpu ? 1 : 0; });
	window.ThreadClobbered = CaptureData.Threads.map(function() { return 0; });
	window.ThreadBufferSizes = CaptureData.Threads.map(function(Thread) { return Thread.BufferSize; });
	window.ThreadGroupTimeArray = CaptureData.Threads.map(function() {
		return new Array(window.GroupInfo.length).fill(0);
	});
	window.MetaNames = [];
	window.CounterInfo = CaptureData.Counters.map(function(Counter) {
		return MakeCounter(
			Counter.Id,
			Counter.Parent,
			Counter.Sibling,
			Counter.FirstChild,
			Counter.Level,
			Counter.Name,
			Counter.Value,
			Counter.MinimumValue,
			Counter.MaximumValue,
			Counter.Formatted,
			Counter.Limit,
			Counter.FormattedLimit,
			Counter.Format,
			Counter.CounterPercent,
			Counter.BoxPercent,
			Counter.HistoryData
		);
	});
	window.Frames = CaptureData.Frames.map(function(Frame) {
		var Result = MakeFrame(
			Frame.Id,
			Frame.FrameStart,
			Frame.FrameEnd,
			Frame.FrameStartGpu,
			Frame.FrameEndGpu,
			Frame.Times,
			Frame.Types,
			Frame.TimerIds,
			Frame.Labels,
			Frame.Paused,
			Frame.Incomplete,
			0,
			0,
			0,
			0,
			0,
			0,
			0,
			0,
			Frame.FrameEnd,
			Frame.FrameEnd,
			Frame.GpuTimeMilliseconds
		);
		Result.gpuincomplete = !!Frame.GpuIncomplete;
		return Result;
	});
	window.gCpuCoreFreqData = undefined;
	window.gDmContextData = undefined;
	window.ExtensionList = ["GeneralInfo"];
	window.EnabledFastFlags = ["MicroProfilerPlatformInfoJson"];
	window.CGlobalLabels = [];
	window.CSwitchThreadInOutCpu = [];
	window.CSwitchTime = [];
	window.CSwitchThreads = {};
	window.g_TickToTimeScale = CaptureData.TickToTimeScale;
}]=]

function NativeViewerExporter.Export(capture: CaptureResult, options: NativeViewerExportOptions?): string
	assert(#capture.Frames > 0, "There are no frames to export")

	local selectedOptions: NativeViewerExportOptions = options or {}
	local sourceFrames = if selectedOptions.IncludeTimingOnlyFrames == false and #capture.DetailedFrames > 0
		then capture.DetailedFrames
		else capture.Frames
	local maximumFrames = selectedOptions.MaximumFrames
	if maximumFrames ~= nil then
		assert(
			maximumFrames == math.floor(maximumFrames) and maximumFrames >= 1 and maximumFrames <= #sourceFrames,
			"Choose a whole number of frames between 1 and the number captured"
		)
		if maximumFrames < #sourceFrames then
			local retainedFrames = table.create(maximumFrames) :: { FrameSample }
			local firstFrameIndex = #sourceFrames - maximumFrames + 1
			for frameIndex = firstFrameIndex, #sourceFrames do
				table.insert(retainedFrames, sourceFrames[frameIndex])
			end
			sourceFrames = retainedFrames
		end
	end
	local cpuBaseTick = sourceFrames[1].TickStartCpu
	local gpuBaseTick = resolveGpuBaseTick(capture, sourceFrames, cpuBaseTick)
	local threads, threadIndicesById = buildThreads(capture, sourceFrames)
	local frames, timerIds = buildFrames(capture, sourceFrames, threads, threadIndicesById, cpuBaseTick, gpuBaseTick)
	local timers, timerCountsByGroupId, maximumTimerGroupId = buildTimers(capture, timerIds)
	local groups = buildGroups(capture, timerCountsByGroupId, maximumTimerGroupId)
	local counters = buildCounters(capture, sourceFrames)
	local platformInfo = buildPlatformInfo(capture, threads, timers, frames, selectedOptions.PlatformInfo)

	local data: ViewerCaptureData = {
		Format = format,
		DumpHost = selectedOptions.DumpHost or (game.Name .. " / ProcessCommand"),
		DumpUtcCaptureTime = selectedOptions.UtcCaptureTime or DateTime.now().UnixTimestamp,
		AggregateFrameCount = #frames,
		AggregateTimeMilliseconds = resolveAggregateTimeMilliseconds(frames),
		PlaceId = selectedOptions.PlaceId or game.PlaceId,
		TickToTimeScale = capture.TickToMsCpu,
		PlatformInfo = platformInfo,
		Groups = groups,
		Timers = timers,
		Threads = threads,
		Counters = counters,
		Frames = frames,
	}

	return initFunctionPrefix .. escapeJsonForScript(data) .. initFunctionSuffix
end

export type NativeViewerExporterModule = typeof(NativeViewerExporter)

return table.freeze(NativeViewerExporter)
