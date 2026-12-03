--!strict

local CaptureDecoder = require(script.Parent.CaptureDecoder)

type CaptureResult = CaptureDecoder.CaptureResult
type FrameSample = CaptureDecoder.FrameSample
type ScopeStat = CaptureDecoder.ScopeStat
type EventStorageCatalog = CaptureDecoder.EventStorageCatalog
type DescriptorCatalog = CaptureDecoder.DescriptorCatalog
type FrameAnalysis = CaptureDecoder.FrameAnalysis
type FrameEventCoverage = CaptureDecoder.FrameEventCoverage

type TickInterval = {
	StartTick: number,
	EndTick: number,
}

type TimelineAnalysis = {
	scopes: { ScopeStat },
	rawEntryCount: number,
	threadCount: number,
	unmatchedExits: number,
	openScopes: number,
	activeMilliseconds: number,
}

local uint32Scale = 2 ^ 32
local timestampModulus = 2 ^ 48
local logEntrySize = 8
local timerIdMask = 0x1FFF
local timerIdRange = timerIdMask + 1
local eventTypeExit = 0
local eventTypeEnter = 1

local EventDecoder = {}

local function unwrapTimestamp(rawTimestamp: number, referenceTick: number): number
	local turns = math.floor((referenceTick - rawTimestamp) / timestampModulus + 0.5)
	return rawTimestamp + turns * timestampModulus
end

local function measureIntervalUnion(intervals: { TickInterval }, tickToMilliseconds: number): number
	if #intervals == 0 then
		return 0
	end

	table.sort(intervals, function(left: TickInterval, right: TickInterval): boolean
		if left.StartTick == right.StartTick then
			return left.EndTick < right.EndTick
		end
		return left.StartTick < right.StartTick
	end)

	local activeTicks = 0
	local rangeStart = intervals[1].StartTick
	local rangeEnd = intervals[1].EndTick
	for index = 2, #intervals do
		local interval = intervals[index]
		if interval.StartTick <= rangeEnd then
			rangeEnd = math.max(rangeEnd, interval.EndTick)
		else
			activeTicks += rangeEnd - rangeStart
			rangeStart = interval.StartTick
			rangeEnd = interval.EndTick
		end
	end
	activeTicks += rangeEnd - rangeStart
	return activeTicks * tickToMilliseconds
end

local function finalizeScopes(stats: { [number]: ScopeStat }, frameMilliseconds: number): { ScopeStat }
	local scopes: { ScopeStat } = {}
	for _, stat in stats do
		stat.AverageCallMilliseconds = stat.InclusiveMilliseconds / stat.CallCount
		stat.PercentOfFrame = if frameMilliseconds > 0 then stat.InclusiveMilliseconds / frameMilliseconds * 100 else 0
		if #stat.ThreadIds > 1 then
			table.sort(stat.ThreadIds)
		end
		scopes[#scopes + 1] = stat
	end
	table.sort(scopes, function(left: ScopeStat, right: ScopeStat): boolean
		if left.InclusiveMilliseconds == right.InclusiveMilliseconds then
			return left.DisplayName < right.DisplayName
		end
		return left.InclusiveMilliseconds > right.InclusiveMilliseconds
	end)
	return scopes
end

local function analyzeTimeline(capture: CaptureResult, frame: FrameSample, isGpu: boolean): TimelineAnalysis
	local frameStart = if isGpu then frame.TickStartGpu else frame.TickStartCpu
	local frameEnd = if isGpu then frame.TickEndGpu else frame.TickEndCpu
	local tickScale = if isGpu then capture.TickToMsGpu else capture.TickToMsCpu
	local duration = if isGpu then (frameEnd - frameStart) * tickScale else frame.DurationMilliseconds
	local result: TimelineAnalysis = {
		scopes = {},
		rawEntryCount = 0,
		threadCount = 0,
		unmatchedExits = 0,
		openScopes = 0,
		activeMilliseconds = 0,
	}
	if isGpu and (not frame.HasGpuTiming or frameEnd <= frameStart) then
		return result
	end

	local stats: { [number]: ScopeStat } = {}
	local threadsByKey: { [number]: { [number]: boolean } } = {}
	local threadsSeen: { [number]: boolean } = {}
	local intervals: { TickInterval } = {}
	local scriptNames = capture.Descriptors.ScriptNamesByTimerId
	local timerStack = table.create(64) :: { number }
	local timeStack = table.create(64) :: { number }
	local scriptStack = table.create(64) :: { number }

	local function addScope(timerId: number, scriptId: number, threadId: number, startTick: number, endTick: number): ()
		startTick = math.max(startTick, frameStart)
		endTick = math.min(endTick, frameEnd)
		if endTick <= startTick then
			return
		end

		if not isGpu and scriptNames[timerId] ~= nil then
			scriptId = timerId
		end
		local key = timerId + scriptId * timerIdRange
		local stat = stats[key]
		if stat == nil then
			local timer = capture.Descriptors.TimersById[timerId]
			local name = if timer then timer.Name else string.format("Timer #%d", timerId)
			local groupId = if timer then timer.GroupId else 0
			local group = capture.Descriptors.GroupsById[groupId]
			local scriptName = if scriptId ~= 0 then scriptNames[scriptId] else nil
			local displayName = name
			if scriptName then
				displayName = if scriptId == timerId then "Script: " .. scriptName else scriptName .. " > " .. name
			end
			stat = {
				Timeline = if isGpu then "GPU" else "CPU",
				TimerId = timerId,
				Name = name,
				DisplayName = displayName,
				ScriptTimerId = if scriptId ~= 0 then scriptId else nil,
				ScriptName = scriptName,
				GroupId = groupId,
				GroupName = if group then group.Name else string.format("Group #%d", groupId),
				Color = if timer then timer.Color else if isGpu then 0xA978FF else 0x8A94A6,
				InclusiveMilliseconds = 0,
				AverageCallMilliseconds = 0,
				MaxCallMilliseconds = 0,
				PercentOfFrame = 0,
				CallCount = 0,
				ThreadIds = { threadId },
			}
			stats[key] = stat
		elseif stat.ThreadIds[1] ~= threadId then
			local threads = threadsByKey[key]
			if threads == nil then
				threads = { [stat.ThreadIds[1]] = true }
				threadsByKey[key] = threads
			end
			if not threads[threadId] then
				threads[threadId] = true
				stat.ThreadIds[#stat.ThreadIds + 1] = threadId
			end
		end

		local milliseconds = (endTick - startTick) * tickScale
		stat.InclusiveMilliseconds += milliseconds
		stat.MaxCallMilliseconds = math.max(stat.MaxCallMilliseconds, milliseconds)
		stat.CallCount += 1
		if isGpu then
			intervals[#intervals + 1] = { StartTick = startTick, EndTick = endTick }
		end
	end

	for _, log in frame.ThreadLogs do
		if log.IsRemoved or log.LogEntriesNum == 0 or log.LogStartLocator == 0 then
			continue
		end
		local thread = capture.Descriptors.ThreadsById[log.ThreadId]
		if (thread ~= nil and thread.IsGpu) ~= isGpu then
			continue
		end
		local entries = capture.EventDataByLocator[log.LogStartLocator]
		if entries == nil then
			continue
		end

		if not threadsSeen[log.ThreadId] then
			threadsSeen[log.ThreadId] = true
			result.threadCount += 1
		end
		result.rawEntryCount += log.LogEntriesNum
		local depth = 0

		for index = 0, log.LogEntriesNum - 1 do
			local offset = index * logEntrySize
			local high = buffer.readu32(entries, offset + 4)
			local eventType = bit32.rshift(high, 29)
			if eventType ~= eventTypeEnter and eventType ~= eventTypeExit then
				continue
			end
			local timerId = bit32.band(bit32.rshift(high, 16), timerIdMask)
			if timerId == 0 then
				continue
			end
			local low = buffer.readu32(entries, offset)
			local timestamp = unwrapTimestamp(low + bit32.band(high, 0xFFFF) * uint32Scale, frameStart)
			if eventType == eventTypeEnter then
				local scriptId = if depth > 0 then scriptStack[depth] else 0
				if not isGpu and scriptNames[timerId] ~= nil then
					scriptId = timerId
				end
				depth += 1
				timerStack[depth] = timerId
				timeStack[depth] = timestamp
				scriptStack[depth] = scriptId
				continue
			end

			local match = depth
			while match > 0 and timerStack[match] ~= timerId do
				match -= 1
			end
			local startTick, scriptId = frameStart, 0
			if match > 0 then
				startTick, scriptId = timeStack[match], scriptStack[match]
				depth = match - 1
			else
				result.unmatchedExits += 1
			end
			addScope(timerId, scriptId, log.ThreadId, startTick, timestamp)
		end

		result.openScopes += depth
		for index = 1, depth do
			addScope(timerStack[index], scriptStack[index], log.ThreadId, timeStack[index], frameEnd)
		end
	end

	result.scopes = finalizeScopes(stats, duration)
	if isGpu then
		result.activeMilliseconds = measureIntervalUnion(intervals, tickScale)
	end
	return result
end

local function snapshotFrameEvents(data: buffer, storage: EventStorageCatalog, frame: FrameSample, descriptors: DescriptorCatalog): (FrameEventCoverage, { [number]: buffer })
	local eventDataByLocator: { [number]: buffer } = {}
	local capturedCpuThreadIds: { number } = {}
	local missingCpuThreadIds: { number } = {}
	local capturedGpuThreadIds: { number } = {}
	local missingGpuThreadIds: { number } = {}

	for _, threadLog in frame.ThreadLogs do
		if threadLog.IsRemoved or threadLog.LogEntriesNum == 0 or threadLog.LogStartLocator == 0 then
			continue
		end

		local descriptor = descriptors.ThreadsById[threadLog.ThreadId]
		local isGpu = descriptor ~= nil and descriptor.IsGpu

		if isGpu and not frame.HasGpuTiming then
			continue
		end

		local entries = CaptureDecoder.CopyThreadLog(data, storage, threadLog)
		local capturedIds = if isGpu then capturedGpuThreadIds else capturedCpuThreadIds
		local missingIds = if isGpu then missingGpuThreadIds else missingCpuThreadIds
		if entries then
			capturedIds[#capturedIds + 1] = threadLog.ThreadId
			eventDataByLocator[threadLog.LogStartLocator] = entries
		else
			missingIds[#missingIds + 1] = threadLog.ThreadId
		end
	end

	table.sort(capturedCpuThreadIds)
	table.sort(missingCpuThreadIds)
	table.sort(capturedGpuThreadIds)
	table.sort(missingGpuThreadIds)
	local capturedCpuThreadCount = #capturedCpuThreadIds
	local expectedCpuThreadCount = capturedCpuThreadCount + #missingCpuThreadIds
	local capturedGpuThreadCount = #capturedGpuThreadIds
	local expectedGpuThreadCount = capturedGpuThreadCount + #missingGpuThreadIds

	return {
		ExpectedCpuThreadCount = expectedCpuThreadCount,
		CapturedCpuThreadCount = capturedCpuThreadCount,
		EventCoveragePercent = if expectedCpuThreadCount > 0 then capturedCpuThreadCount / expectedCpuThreadCount * 100 else 0,
		IsPartial = expectedCpuThreadCount > 0 and capturedCpuThreadCount < expectedCpuThreadCount,
		CapturedCpuThreadIds = capturedCpuThreadIds,
		MissingCpuThreadIds = missingCpuThreadIds,
		ExpectedGpuThreadCount = expectedGpuThreadCount,
		CapturedGpuThreadCount = capturedGpuThreadCount,
		GpuEventCoveragePercent = if expectedGpuThreadCount > 0 then capturedGpuThreadCount / expectedGpuThreadCount * 100 else 0,
		IsGpuPartial = expectedGpuThreadCount > 0 and capturedGpuThreadCount < expectedGpuThreadCount,
		CapturedGpuThreadIds = capturedGpuThreadIds,
		MissingGpuThreadIds = missingGpuThreadIds,
		HasCpuData = capturedCpuThreadCount > 0,
		HasGpuData = capturedGpuThreadCount > 0,
	}, eventDataByLocator
end

function EventDecoder.SelectDetailedFrames(data: buffer, frames: { FrameSample }, descriptors: DescriptorCatalog): ({ FrameSample }, { [number]: buffer? }, { [number]: FrameEventCoverage? })
	local storage = CaptureDecoder.BuildEventStorage(data, frames)
	local selected: { FrameSample } = {}
	local eventDataByLocator: { [number]: buffer? } = {}
	local coverageByFrameAbsoluteId: { [number]: FrameEventCoverage? } = {}

	for _, frame in frames do
		if frame.IsPaused or frame.IsIncomplete then
			continue
		end

		local coverage, frameEventData = snapshotFrameEvents(data, storage, frame, descriptors)
		coverageByFrameAbsoluteId[frame.FrameAbsoluteId] = coverage
		if not coverage.HasCpuData and not coverage.HasGpuData then
			continue
		end

		selected[#selected + 1] = frame
		for locator, entries in frameEventData do
			eventDataByLocator[locator] = entries
		end
	end

	return selected, eventDataByLocator, coverageByFrameAbsoluteId
end

function EventDecoder.AnalyzeFrame(capture: CaptureResult, frame: FrameSample): FrameAnalysis
	assert(not frame.IsIncomplete, "This frame wasn't fully captured")

	local cpu = analyzeTimeline(capture, frame, false)
	local gpu = analyzeTimeline(capture, frame, true)
	local scripts: { ScopeStat } = {}
	for _, scope in cpu.scopes do
		if scope.ScriptTimerId == scope.TimerId then
			scripts[#scripts + 1] = scope
		end
	end

	local coverage = capture.EventCoverageByFrameAbsoluteId[frame.FrameAbsoluteId]
	local cpuThreads = if coverage then coverage.CapturedCpuThreadCount else cpu.threadCount
	local gpuThreads = if coverage then coverage.CapturedGpuThreadCount else gpu.threadCount
	return {
		Frame = frame,
		TotalMilliseconds = frame.DurationMilliseconds,
		CpuMilliseconds = frame.DurationCpuMilliseconds,
		GpuMilliseconds = frame.DurationGpuMilliseconds,
		GpuActiveMilliseconds = gpu.activeMilliseconds,
		Scopes = cpu.scopes,
		GpuScopes = gpu.scopes,
		ScriptScopes = scripts,
		RawEntryCount = cpu.rawEntryCount,
		RawGpuEntryCount = gpu.rawEntryCount,
		CpuThreadCount = cpuThreads,
		ExpectedCpuThreadCount = if coverage then coverage.ExpectedCpuThreadCount else cpuThreads,
		CapturedCpuThreadCount = cpuThreads,
		EventCoveragePercent = if coverage then coverage.EventCoveragePercent else 100,
		IsPartial = if coverage then coverage.IsPartial else false,
		MissingCpuThreadIds = if coverage then table.clone(coverage.MissingCpuThreadIds) else {},
		ExpectedGpuThreadCount = if coverage then coverage.ExpectedGpuThreadCount else gpuThreads,
		CapturedGpuThreadCount = gpuThreads,
		GpuEventCoveragePercent = if coverage then coverage.GpuEventCoveragePercent else if gpuThreads > 0 then 100 else 0,
		IsGpuPartial = if coverage then coverage.IsGpuPartial else false,
		MissingGpuThreadIds = if coverage then table.clone(coverage.MissingGpuThreadIds) else {},
		HasGpuData = gpuThreads > 0,
		UnmatchedExitCount = cpu.unmatchedExits,
		OpenScopeCount = cpu.openScopes,
		UnmatchedGpuExitCount = gpu.unmatchedExits,
		OpenGpuScopeCount = gpu.openScopes,
	}
end

return table.freeze(EventDecoder)
