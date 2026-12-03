--!strict

export type MicroProfilerServiceApi = MicroProfilerService

export type TimelineKind = "CPU" | "GPU"

export type CommandResponse = {
	CommandId: number,
	BytesWritten: number,
	Accepted: boolean,
}

export type CompatibilityInfo = {
	BytesWritten: number,
	VersionWords: { number },
	BackendStatusWord: number,
}

export type ThreadLogSample = {
	ThreadId: number,
	LogEntriesNum: number,
	LogStartLocator: number,
	IsRemoved: boolean,
}

export type FrameEventCoverage = {
	ExpectedCpuThreadCount: number,
	CapturedCpuThreadCount: number,
	EventCoveragePercent: number,
	IsPartial: boolean,
	CapturedCpuThreadIds: { number },
	MissingCpuThreadIds: { number },
	ExpectedGpuThreadCount: number,
	CapturedGpuThreadCount: number,
	GpuEventCoveragePercent: number,
	IsGpuPartial: boolean,
	CapturedGpuThreadIds: { number },
	MissingGpuThreadIds: { number },
	HasCpuData: boolean,
	HasGpuData: boolean,
}

export type FrameSample = {
	FrameId: number,
	FrameAbsoluteId: number,
	TickStartCpu: number,
	TickEndCpu: number,
	TickStartGpu: number,
	TickEndGpu: number,
	DurationMilliseconds: number,
	DurationCpuMilliseconds: number,
	DurationGpuMilliseconds: number?,
	HasGpuTiming: boolean,
	IsPaused: boolean,
	IsIncomplete: boolean,
	ThreadLogs: { ThreadLogSample },
}

export type TimerDescriptor = {
	TimerId: number,
	Name: string,
	GroupId: number,
	Color: number,
	IsUserTimer: boolean,
}

export type GroupDescriptor = {
	GroupId: number,
	Name: string,
	Color: number,
	IsGpu: boolean,
}

export type ThreadDescriptor = {
	ThreadId: number,
	Name: string,
	BufferSize: number,
	IsGpu: boolean,
}

export type CounterDescriptor = {
	CounterId: number,
	Name: string,
	ParentId: number,
	SiblingId: number,
	FirstChildId: number,
	Level: number,
}

export type CounterSample = {
	FrameId: number,
	Value: number,
}

export type CounterSeries = {
	CounterId: number,
	Samples: { CounterSample },
	CurrentValue: number,
	MinimumValue: number,
	MaximumValue: number,
}

export type CounterCatalog = {
	Counters: { CounterDescriptor },
	CountersById: { [number]: CounterDescriptor? },
	SeriesById: { [number]: CounterSeries? },
}

export type DescriptorCatalog = {
	Timers: { TimerDescriptor },
	Groups: { GroupDescriptor },
	Threads: { ThreadDescriptor },
	TimersById: { [number]: TimerDescriptor? },
	GroupsById: { [number]: GroupDescriptor? },
	ThreadsById: { [number]: ThreadDescriptor? },

	ScriptNamesByTimerId: { [number]: string? },
}

export type ScopeStat = {
	Timeline: TimelineKind,
	TimerId: number,
	Name: string,
	DisplayName: string,
	ScriptTimerId: number?,
	ScriptName: string?,
	GroupId: number,
	GroupName: string,
	Color: number,
	InclusiveMilliseconds: number,
	AverageCallMilliseconds: number,
	MaxCallMilliseconds: number,
	PercentOfFrame: number,
	CallCount: number,
	ThreadIds: { number },
}

export type FrameAnalysis = {
	Frame: FrameSample,
	TotalMilliseconds: number,
	CpuMilliseconds: number,
	GpuMilliseconds: number?,
	GpuActiveMilliseconds: number,
	Scopes: { ScopeStat },
	GpuScopes: { ScopeStat },

	ScriptScopes: { ScopeStat },

	RawEntryCount: number,
	RawGpuEntryCount: number,

	CpuThreadCount: number,
	ExpectedCpuThreadCount: number,
	CapturedCpuThreadCount: number,
	EventCoveragePercent: number,
	IsPartial: boolean,
	MissingCpuThreadIds: { number },
	ExpectedGpuThreadCount: number,
	CapturedGpuThreadCount: number,
	GpuEventCoveragePercent: number,
	IsGpuPartial: boolean,
	MissingGpuThreadIds: { number },
	HasGpuData: boolean,

	UnmatchedExitCount: number,
	OpenScopeCount: number,
	UnmatchedGpuExitCount: number,
	OpenGpuScopeCount: number,
}

export type CaptureResult = {
	RequestedDurationSeconds: number,
	ActualDurationSeconds: number,
	FrameLimit: number,
	SlotId: number,
	ByteCount: number,
	EventByteCount: number,

	Data: buffer,
	EventDataByLocator: { [number]: buffer? },

	EventCoverageByFrameAbsoluteId: { [number]: FrameEventCoverage? },

	TickToMsCpu: number,
	TickToMsGpu: number,
	BaselineFrameAbsoluteId: number,

	Frames: { FrameSample },
	DetailedFrames: { FrameSample },

	Descriptors: DescriptorCatalog,
	Counters: CounterCatalog,
	StartResponse: CommandResponse,
	StopResponse: CommandResponse,
}

type DescriptorCandidate = {
	Offset: number,
	Id: number,
	Name: string,
	Value: number,
	Flag: boolean,
}

type FrameObjectCandidate = {
	FrameId: number,
	FrameAbsoluteId: number,
	TickStartCpu: number,
	TickEndCpu: number,
	TickStartGpu: number,
	TickEndGpu: number,
	IsPaused: boolean,
	IsIncomplete: boolean,
	ObjectOffset: number,
	VtableOffset: number,
	VtableSize: number,
	ObjectSize: number,
}

type ChunkDescriptor = {
	ChunkId: number,
	Kind: number,
	PayloadOffset: number,
	ByteCount: number,
}

type CounterCandidate = CounterDescriptor & {
	RecordOffset: number,
	RecordEndOffset: number,
}

type PackedRun = {
	Offset: number,
	FirstFrameId: number,
	Values: { number },
}

export type EventChunk = {
	ChunkId: number,
	PayloadOffset: number,
	ByteCount: number,
	EntryCount: number,
	FirstLogicalEntryIndex: number,
	LastLogicalEntryIndexExclusive: number,
}

export type EventStorageCatalog = {
	ChunksById: { [number]: EventChunk? },
}

type ReferencedRange = {
	LastLogicalEntryIndexExclusive: number,
}

local magic = "A0BF"
local cpuScaleOffset = 152
local gpuScaleOffset = 156
local uint32Scale = 2 ^ 32
local timerIdMask = 0x1FFF
local scriptTimerPrefix = "Script_"
local scriptTimerPrefixLength = #scriptTimerPrefix
local containerIndexKind = 0x0409
local eventChunkKind = 0x041A
local auxiliaryChunkKind = 0x042E
local counterHistorySubtype = 5
local chunkHeaderSize = 16
local chunkDescriptorOffset = 0x60
local chunkDescriptorSize = 0x28
local maximumIndexSearchBytes = 0x4000
local maximumFlatBufferSize = 4096
local maximumDescriptorGap = 256
local packedWordMask = 0x3FFFFFFF
local packedWordTagMask = 0xC0000000
local packedWordTag = 0x80000000
local packedSampleSize = 12
local logEntrySize = 8

local CaptureDecoder = {}

local function readU64AsNumber(data: buffer, offset: number): number
	local low = buffer.readu32(data, offset)
	local high = buffer.readu32(data, offset + 4)
	return low + high * uint32Scale
end

local function readTableFieldOffset(data: buffer, vtableOffset: number, vtableSize: number, fieldIndex: number): number
	local entryOffset = vtableOffset + 4 + fieldIndex * 2
	if entryOffset + 2 > vtableOffset + vtableSize then
		return 0
	end
	return buffer.readu16(data, entryOffset)
end

local function readFlatBufferString(data: buffer, dataSize: number, objectOffset: number, fieldOffset: number, objectSize: number): string?
	if fieldOffset == 0 or fieldOffset + 4 > objectSize then
		return nil
	end

	local fieldAddress = objectOffset + fieldOffset
	local relativeOffset = buffer.readu32(data, fieldAddress)
	local stringOffset = fieldAddress + relativeOffset
	if relativeOffset == 0 or stringOffset + 5 > dataSize then
		return nil
	end

	local stringSize = buffer.readu32(data, stringOffset)
	if stringSize == 0 or stringSize > 2048 or stringOffset + 5 + stringSize > dataSize or buffer.readu8(data, stringOffset + 4 + stringSize) ~= 0 then
		return nil
	end

	return buffer.readstring(data, stringOffset + 4, stringSize)
end

local function parseThreadLogs(data: buffer, dataSize: number, objectOffset: number, vtableOffset: number, vtableSize: number, objectSize: number): { ThreadLogSample }
	local fieldOffset = readTableFieldOffset(data, vtableOffset, vtableSize, 10)
	if fieldOffset == 0 or fieldOffset + 4 > objectSize then
		return {}
	end

	local fieldAddress = objectOffset + fieldOffset
	local vectorOffset = fieldAddress + buffer.readu32(data, fieldAddress)
	if vectorOffset + 4 > dataSize then
		return {}
	end

	local count = buffer.readu32(data, vectorOffset)
	local entriesOffset = vectorOffset + 4
	if count > 4096 or entriesOffset + count * 24 > dataSize then
		return {}
	end

	local logs = table.create(count) :: { ThreadLogSample }
	for index = 0, count - 1 do
		local entryOffset = entriesOffset + index * 24
		logs[index + 1] = {
			ThreadId = buffer.readu32(data, entryOffset),
			LogEntriesNum = buffer.readu32(data, entryOffset + 4),
			LogStartLocator = readU64AsNumber(data, entryOffset + 8),
			IsRemoved = buffer.readu8(data, entryOffset + 16) ~= 0,
		}
	end
	return logs
end

function CaptureDecoder.ParseDescriptors(data: buffer): DescriptorCatalog
	local dataSize = buffer.len(data)
	local timersById: { [number]: TimerDescriptor? } = {}
	local groupsById: { [number]: GroupDescriptor? } = {}
	local threadsById: { [number]: ThreadDescriptor? } = {}
	local scriptNamesByTimerId: { [number]: string? } = {}
	local otherCandidates = table.create(256) :: { DescriptorCandidate }
	local firstTimerOffset = math.huge
	local lastTimerOffset = 0

	for objectOffset = 0, dataSize - 20, 4 do
		local vtableDistance = buffer.readi32(data, objectOffset)
		if vtableDistance <= 0 or vtableDistance > objectOffset then
			continue
		end

		local vtableOffset = objectOffset - vtableDistance
		if vtableOffset + 10 > dataSize then
			continue
		end

		local vtableSize = buffer.readu16(data, vtableOffset)
		local objectSize = buffer.readu16(data, vtableOffset + 2)
		if vtableSize < 10 or vtableSize > 14 or objectSize < 12 or objectSize > 32 or vtableOffset + vtableSize > objectOffset or objectOffset + objectSize > dataSize then
			continue
		end

		local idField = readTableFieldOffset(data, vtableOffset, vtableSize, 0)
		local nameField = readTableFieldOffset(data, vtableOffset, vtableSize, 1)
		if idField == 0 or idField + 4 > objectSize or nameField == 0 or nameField + 4 > objectSize then
			continue
		end

		local id = buffer.readu32(data, objectOffset + idField)
		if id == 0 or id > 65535 then
			continue
		end

		local name = readFlatBufferString(data, dataSize, objectOffset, nameField, objectSize)
		if name == nil then
			continue
		end

		local valueField = readTableFieldOffset(data, vtableOffset, vtableSize, 2)
		if valueField == 0 or valueField + 4 > objectSize then
			continue
		end

		local value = buffer.readu32(data, objectOffset + valueField)
		local fourthField = readTableFieldOffset(data, vtableOffset, vtableSize, 3)
		local fifthField = readTableFieldOffset(data, vtableOffset, vtableSize, 4)

		if fourthField ~= 0 and fourthField + 4 <= objectSize and value >= 1 and value <= 512 and id <= timerIdMask then
			local color = buffer.readu32(data, objectOffset + fourthField)
			if color <= 0xFFFFFF and timersById[id] == nil then
				timersById[id] = {
					TimerId = id,
					Name = name,
					GroupId = value,
					Color = color,
					IsUserTimer = fifthField ~= 0 and fifthField < objectSize and buffer.readu8(data, objectOffset + fifthField) ~= 0,
				}
				if string.sub(name, 1, scriptTimerPrefixLength) == scriptTimerPrefix then
					scriptNamesByTimerId[id] = string.sub(name, scriptTimerPrefixLength + 1)
				end
				firstTimerOffset = math.min(firstTimerOffset, objectOffset)
				lastTimerOffset = math.max(lastTimerOffset, objectOffset)
				continue
			end
		end

		otherCandidates[#otherCandidates + 1] = {
			Offset = objectOffset,
			Id = id,
			Name = name,
			Value = value,
			Flag = fourthField ~= 0 and fourthField < objectSize and buffer.readu8(data, objectOffset + fourthField) ~= 0,
		}
	end

	for _, candidate in otherCandidates do

		if candidate.Offset < firstTimerOffset and candidate.Id <= 512 and groupsById[candidate.Id] == nil then
			groupsById[candidate.Id] = {
				GroupId = candidate.Id,
				Name = candidate.Name,
				Color = candidate.Value,
				IsGpu = candidate.Flag,
			}

		elseif candidate.Offset > lastTimerOffset and candidate.Value >= 4096 and candidate.Value <= 64 * 1024 * 1024 and threadsById[candidate.Id] == nil then
			threadsById[candidate.Id] = {
				ThreadId = candidate.Id,
				Name = candidate.Name,
				BufferSize = candidate.Value,
				IsGpu = candidate.Flag,
			}
		end
	end

	local timers: { TimerDescriptor } = {}
	for _, descriptor in timersById do
		if descriptor then
			table.insert(timers, descriptor)
		end
	end
	table.sort(timers, function(left: TimerDescriptor, right: TimerDescriptor): boolean
		return left.TimerId < right.TimerId
	end)

	local groups: { GroupDescriptor } = {}
	for _, descriptor in groupsById do
		if descriptor then
			table.insert(groups, descriptor)
		end
	end
	table.sort(groups, function(left: GroupDescriptor, right: GroupDescriptor): boolean
		return left.GroupId < right.GroupId
	end)

	local threads: { ThreadDescriptor } = {}
	for _, descriptor in threadsById do
		if descriptor then
			table.insert(threads, descriptor)
		end
	end
	table.sort(threads, function(left: ThreadDescriptor, right: ThreadDescriptor): boolean
		return left.ThreadId < right.ThreadId
	end)

	return {
		Timers = timers,
		Groups = groups,
		Threads = threads,
		TimersById = timersById,
		GroupsById = groupsById,
		ThreadsById = threadsById,
		ScriptNamesByTimerId = scriptNamesByTimerId,
	}
end

local function scanFrames(data: buffer, dataSize: number, tickToMsCpu: number, tickToMsGpu: number, minimumAbsoluteId: number): { FrameSample }
	local candidates = table.create(256) :: { FrameObjectCandidate }
	local seenAbsoluteIds: { [number]: boolean } = {}

	for objectOffset = 0, dataSize - 52, 4 do

		local vtableDistance = buffer.readi32(data, objectOffset)
		if vtableDistance <= 0 or vtableDistance > objectOffset then
			continue
		end

		local vtableOffset = objectOffset - vtableDistance
		if vtableOffset + 26 > dataSize then
			continue
		end

		local vtableSize = buffer.readu16(data, vtableOffset)
		local objectSize = buffer.readu16(data, vtableOffset + 2)
		if vtableSize < 26 or vtableSize > 128 or objectSize < 32 or objectSize > 256 or vtableOffset + vtableSize > objectOffset or objectOffset + objectSize > dataSize then
			continue
		end

		local frameIdField = readTableFieldOffset(data, vtableOffset, vtableSize, 0)
		local absoluteIdField = readTableFieldOffset(data, vtableOffset, vtableSize, 1)
		local tickStartField = readTableFieldOffset(data, vtableOffset, vtableSize, 2)
		local tickEndField = readTableFieldOffset(data, vtableOffset, vtableSize, 3)
		local tickStartGpuField = readTableFieldOffset(data, vtableOffset, vtableSize, 4)
		local tickEndGpuField = readTableFieldOffset(data, vtableOffset, vtableSize, 5)
		if frameIdField == 0 or absoluteIdField == 0 or tickStartField == 0 or tickEndField == 0 or frameIdField + 4 > objectSize or absoluteIdField + 4 > objectSize or tickStartField + 8 > objectSize or tickEndField + 8 > objectSize then
			continue
		end

		local frameId = buffer.readu32(data, objectOffset + frameIdField)
		local absoluteId = buffer.readu32(data, objectOffset + absoluteIdField)
		local tickStart = readU64AsNumber(data, objectOffset + tickStartField)
		local tickEnd = readU64AsNumber(data, objectOffset + tickEndField)
		local tickStartGpu = if tickStartGpuField ~= 0 and tickStartGpuField + 8 <= objectSize
			then readU64AsNumber(data, objectOffset + tickStartGpuField)
			else 0
		local tickEndGpu = if tickEndGpuField ~= 0 and tickEndGpuField + 8 <= objectSize
			then readU64AsNumber(data, objectOffset + tickEndGpuField)
			else 0
		if frameId == 0 or absoluteId <= minimumAbsoluteId or absoluteId < frameId or tickEnd <= tickStart or tickEnd - tickStart > 1e13 or seenAbsoluteIds[absoluteId] then
			continue
		end

		local isPausedField = readTableFieldOffset(data, vtableOffset, vtableSize, 8)
		local isIncompleteField = readTableFieldOffset(data, vtableOffset, vtableSize, 9)
		local isPaused = isPausedField ~= 0 and isPausedField < objectSize and buffer.readu8(data, objectOffset + isPausedField) ~= 0
		local isIncomplete = isIncompleteField ~= 0 and isIncompleteField < objectSize and buffer.readu8(data, objectOffset + isIncompleteField) ~= 0

		seenAbsoluteIds[absoluteId] = true
		candidates[#candidates + 1] = {
			FrameId = frameId,
			FrameAbsoluteId = absoluteId,
			TickStartCpu = tickStart,
			TickEndCpu = tickEnd,
			TickStartGpu = tickStartGpu,
			TickEndGpu = tickEndGpu,
			IsPaused = isPaused,
			IsIncomplete = isIncomplete,
			ObjectOffset = objectOffset,
			VtableOffset = vtableOffset,
			VtableSize = vtableSize,
			ObjectSize = objectSize,
		}
	end

	table.sort(candidates, function(left: FrameObjectCandidate, right: FrameObjectCandidate): boolean
		return left.FrameAbsoluteId < right.FrameAbsoluteId
	end)

	local frames = table.create(#candidates) :: { FrameSample }
	for _, candidate in candidates do
		local durationCpuMilliseconds = (candidate.TickEndCpu - candidate.TickStartCpu) * tickToMsCpu
		local gpuTickDelta = candidate.TickEndGpu - candidate.TickStartGpu
		local hasGpuTiming = gpuTickDelta > 0 and gpuTickDelta < 1e13
		frames[#frames + 1] = {
			FrameId = candidate.FrameId,
			FrameAbsoluteId = candidate.FrameAbsoluteId,
			TickStartCpu = candidate.TickStartCpu,
			TickEndCpu = candidate.TickEndCpu,
			TickStartGpu = candidate.TickStartGpu,
			TickEndGpu = candidate.TickEndGpu,
			DurationMilliseconds = durationCpuMilliseconds,
			DurationCpuMilliseconds = durationCpuMilliseconds,
			DurationGpuMilliseconds = if hasGpuTiming then gpuTickDelta * tickToMsGpu else nil,
			HasGpuTiming = hasGpuTiming,
			IsPaused = candidate.IsPaused,
			IsIncomplete = candidate.IsIncomplete,
			ThreadLogs = parseThreadLogs(
				data,
				dataSize,
				candidate.ObjectOffset,
				candidate.VtableOffset,
				candidate.VtableSize,
				candidate.ObjectSize
			),
		}
	end
	return frames
end

local function readTickScales(data: buffer): (number, number)
	local dataSize = buffer.len(data)
	assert(dataSize >= gpuScaleOffset + 4, "The capture data was cut short")
	assert(buffer.readstring(data, 4, 4) == magic, "This isn't an A0BF profiler capture")

	local tickToMsCpu = buffer.readf32(data, cpuScaleOffset)
	local tickToMsGpu = buffer.readf32(data, gpuScaleOffset)
	assert(tickToMsCpu > 0 and tickToMsCpu < 1, "Couldn't read the CPU clock rate")
	assert(tickToMsGpu > 0 and tickToMsGpu < 1, "Couldn't read the GPU clock rate")
	return tickToMsCpu, tickToMsGpu
end

function CaptureDecoder.ParseFrames(data: buffer, minimumAbsoluteIdExclusive: number?): ({ FrameSample }, number, number)
	local dataSize = buffer.len(data)
	local tickToMsCpu, tickToMsGpu = readTickScales(data)
	local frames = scanFrames(
		data,
		dataSize,
		tickToMsCpu,
		tickToMsGpu,
		minimumAbsoluteIdExclusive or 0
	)
	return frames, tickToMsCpu, tickToMsGpu
end

function CaptureDecoder.SelectLatestFrameRun(frames: { FrameSample }, maximumFrames: number): { FrameSample }
	if #frames == 0 then
		return {}
	end

	local firstIndex = #frames
	while firstIndex > 1 and #frames - firstIndex + 1 < maximumFrames do
		local previous = frames[firstIndex - 1]
		local current = frames[firstIndex]
		if current.FrameAbsoluteId ~= previous.FrameAbsoluteId + 1 or current.FrameId ~= previous.FrameId + 1 then
			break
		end
		firstIndex -= 1
	end

	local selected = table.create(#frames - firstIndex + 1) :: { FrameSample }
	for index = firstIndex, #frames do
		selected[index - firstIndex + 1] = frames[index]
	end
	return selected
end

local function findIndexChunk(data: buffer, dataSize: number): (number?, number?)
	if dataSize < chunkHeaderSize then
		return nil, nil
	end

	local searchStart = math.ceil(math.max(0, dataSize - maximumIndexSearchBytes) / 4) * 4
	for offset = searchStart, dataSize - chunkHeaderSize, 4 do
		if bit32.band(buffer.readu32(data, offset), 0xFFFF) ~= containerIndexKind then
			continue
		end

		local payloadSize = buffer.readu32(data, offset + 8)
		if payloadSize == buffer.readu32(data, offset + 12) and offset + chunkHeaderSize + payloadSize == dataSize then
			return offset, payloadSize
		end
	end
	return nil, nil
end

local function readChunks(data: buffer): { ChunkDescriptor }
	local dataSize = buffer.len(data)
	local indexOffset, indexPayloadSize = findIndexChunk(data, dataSize)
	if indexOffset == nil or indexPayloadSize == nil then
		return {}
	end

	local chunks: { ChunkDescriptor } = {}
	local firstDescriptorOffset = indexOffset + chunkHeaderSize + chunkDescriptorOffset
	local lastDescriptorOffset = indexOffset + chunkHeaderSize + indexPayloadSize - chunkDescriptorSize
	for offset = firstDescriptorOffset, lastDescriptorOffset, chunkDescriptorSize do
		local kind = buffer.readu32(data, offset)
		local baseKind = bit32.band(kind, 0xFFFF)
		if baseKind ~= eventChunkKind and baseKind ~= auxiliaryChunkKind then
			break
		end

		local byteCount = buffer.readu32(data, offset + 8)
		local rawByteCount = buffer.readu32(data, offset + 12)
		local payloadOffset = buffer.readu32(data, offset + 16)
		if byteCount == 0 or byteCount ~= rawByteCount or payloadOffset > dataSize or byteCount > dataSize - payloadOffset then
			continue
		end

		chunks[#chunks + 1] = {
			Kind = kind,
			ChunkId = buffer.readu32(data, offset + 4),
			PayloadOffset = payloadOffset,
			ByteCount = byteCount,
		}
	end
	return chunks
end

local function readCounterCandidate(data: buffer, recordOffset: number, chunkEndOffset: number): CounterCandidate?
	if recordOffset + 28 > chunkEndOffset then
		return nil
	end

	local payloadSize = buffer.readu32(data, recordOffset)
	local recordEndOffset = recordOffset + 4 + payloadSize
	if payloadSize < 20 or payloadSize > maximumFlatBufferSize or payloadSize % 4 ~= 0 or recordEndOffset > chunkEndOffset then
		return nil
	end

	local rootOffset = recordOffset + 4
	local rootRelativeOffset = buffer.readu32(data, rootOffset)
	local objectOffset = rootOffset + rootRelativeOffset
	if rootRelativeOffset < 4 or objectOffset % 4 ~= 0 or objectOffset + 12 > recordEndOffset then
		return nil
	end

	local vtableDistance = buffer.readi32(data, objectOffset)
	if vtableDistance <= 0 or vtableDistance > objectOffset - rootOffset then
		return nil
	end

	local vtableOffset = objectOffset - vtableDistance
	if vtableOffset < rootOffset or vtableOffset + 8 > objectOffset then
		return nil
	end

	local vtableSize = buffer.readu16(data, vtableOffset)
	local objectSize = buffer.readu16(data, vtableOffset + 2)
	if vtableSize < 8 or vtableSize > 16 or vtableSize % 2 ~= 0 or objectSize < 12 or objectSize > 32 or vtableOffset + vtableSize > objectOffset or objectOffset + objectSize > recordEndOffset then
		return nil
	end

	local idField = readTableFieldOffset(data, vtableOffset, vtableSize, 0)
	local nameField = readTableFieldOffset(data, vtableOffset, vtableSize, 1)
	if idField == 0 or idField + 4 > objectSize or nameField == 0 or nameField + 4 > objectSize then
		return nil
	end

	local counterId = buffer.readu32(data, objectOffset + idField)
	if counterId == 0 or counterId > 65535 then
		return nil
	end

	local name = readFlatBufferString(data, recordEndOffset, objectOffset, nameField, objectSize)
	if name == nil then
		return nil
	end

	local parentField = readTableFieldOffset(data, vtableOffset, vtableSize, 2)
	local siblingField = readTableFieldOffset(data, vtableOffset, vtableSize, 3)
	local firstChildField = readTableFieldOffset(data, vtableOffset, vtableSize, 4)
	local levelField = readTableFieldOffset(data, vtableOffset, vtableSize, 5)
	local parentId = if parentField ~= 0 and parentField + 4 <= objectSize
		then buffer.readu32(data, objectOffset + parentField)
		else 0
	local siblingId = if siblingField ~= 0 and siblingField + 4 <= objectSize
		then buffer.readu32(data, objectOffset + siblingField)
		else 0
	local firstChildId = if firstChildField ~= 0 and firstChildField + 4 <= objectSize
		then buffer.readu32(data, objectOffset + firstChildField)
		else 0
	local level = if levelField ~= 0 and levelField < objectSize
		then buffer.readu8(data, objectOffset + levelField)
		else 0
	if parentId > 65535 or siblingId > 65535 or firstChildId > 65535 or level > 64 then
		return nil
	end

	return {
		CounterId = counterId,
		Name = name,
		ParentId = parentId,
		SiblingId = siblingId,
		FirstChildId = firstChildId,
		Level = level,
		RecordOffset = recordOffset,
		RecordEndOffset = recordEndOffset,
	}
end

local function findLongestCounterRun(data: buffer, chunk: ChunkDescriptor): { CounterCandidate }
	local candidates: { CounterCandidate } = {}
	local chunkEndOffset = chunk.PayloadOffset + chunk.ByteCount
	for recordOffset = chunk.PayloadOffset, chunkEndOffset - 28, 4 do
		local candidate = readCounterCandidate(data, recordOffset, chunkEndOffset)
		if candidate ~= nil then
			candidates[#candidates + 1] = candidate
		end
	end

	local bestRun: { CounterCandidate } = {}
	for startIndex, startCandidate in candidates do
		if startCandidate.CounterId ~= 1 then
			continue
		end

		local run: { CounterCandidate } = { startCandidate }
		local expectedId = 2
		local lastEndOffset = startCandidate.RecordEndOffset
		for index = startIndex + 1, #candidates do
			local candidate = candidates[index]
			if candidate.RecordOffset - lastEndOffset > maximumDescriptorGap then
				break
			end
			if candidate.CounterId ~= expectedId then
				break
			end
			run[#run + 1] = candidate
			expectedId += 1
			lastEndOffset = candidate.RecordEndOffset
		end
		if #run > #bestRun then
			bestRun = run
		end
	end
	return bestRun
end

local function hasValidHierarchy(candidates: { CounterCandidate }): boolean
	for _, candidate in candidates do
		if candidate.ParentId > #candidates or candidate.SiblingId > #candidates or candidate.FirstChildId > #candidates then
			return false
		end
	end
	return true
end

local function parseCounterDescriptors(data: buffer, chunks: { ChunkDescriptor }): ({ CounterDescriptor }, { [number]: CounterDescriptor? })
	local bestCandidates: { CounterCandidate } = {}
	for _, chunk in chunks do
		if bit32.band(chunk.Kind, 0xFFFF) ~= eventChunkKind then
			continue
		end

		local candidates = findLongestCounterRun(data, chunk)
		if #candidates > #bestCandidates and hasValidHierarchy(candidates) then
			bestCandidates = candidates
		end
		if #bestCandidates >= 64 then
			break
		end
	end

	local counters = table.create(#bestCandidates) :: { CounterDescriptor }
	local countersById: { [number]: CounterDescriptor? } = {}
	for _, candidate in bestCandidates do
		local descriptor: CounterDescriptor = {
			CounterId = candidate.CounterId,
			Name = candidate.Name,
			ParentId = candidate.ParentId,
			SiblingId = candidate.SiblingId,
			FirstChildId = candidate.FirstChildId,
			Level = candidate.Level,
		}
		counters[#counters + 1] = descriptor
		countersById[descriptor.CounterId] = descriptor
	end
	return counters, countersById
end

local function isPackedWord(word: number): boolean
	return bit32.band(word, packedWordTagMask) == packedWordTag
end

local function decodePackedValue(valueBits: buffer, middleWord: number, highWord: number): number
	local middle = bit32.band(middleWord, packedWordMask)
	local high = bit32.band(highWord, packedWordMask)
	buffer.writeu32(valueBits, 0, bit32.lshift(middle, 4))
	buffer.writeu32(valueBits, 4, bit32.bor(bit32.lshift(high, 2), bit32.rshift(middle, 28)))
	return buffer.readf64(valueBits, 0)
end

local function saveRun(runsBySignature: { [string]: { PackedRun } }, firstFrameId: number, offset: number, values: { number }): ()
	if #values == 0 then
		return
	end

	local signature = string.format("%u:%u:%d", firstFrameId, firstFrameId + #values - 1, #values)
	local runs = runsBySignature[signature]
	if runs == nil then
		runs = {}
		runsBySignature[signature] = runs
	end
	runs[#runs + 1] = {
		Offset = offset,
		FirstFrameId = firstFrameId,
		Values = values,
	}
end

local function scanHistoryChunk(data: buffer, chunk: ChunkDescriptor, selectedFrameIds: { [number]: boolean }, valueBits: buffer, runsBySignature: { [string]: { PackedRun } }): ()
	local values: { number } = {}
	local firstFrameId = 0
	local firstOffset = 0
	local previousFrameId: number? = nil
	local offset = chunk.PayloadOffset
	local lastOffset = chunk.PayloadOffset + chunk.ByteCount - packedSampleSize
	while offset <= lastOffset do
		local frameWord = buffer.readu32(data, offset)
		local frameId = bit32.band(frameWord, packedWordMask)
		local isSelectedSample = isPackedWord(frameWord) and selectedFrameIds[frameId] == true
		local middleWord, highWord = 0, 0
		if isSelectedSample then
			middleWord = buffer.readu32(data, offset + 4)
			highWord = buffer.readu32(data, offset + 8)
			isSelectedSample = isPackedWord(middleWord) and isPackedWord(highWord)
		end

		if isSelectedSample then
			if previousFrameId ~= nil and frameId ~= previousFrameId + 1 then
				saveRun(runsBySignature, firstFrameId, firstOffset, values)
				values = {}
			end
			if #values == 0 then
				firstFrameId = frameId
				firstOffset = offset
			end
			values[#values + 1] = decodePackedValue(valueBits, middleWord, highWord)
			previousFrameId = frameId
			offset += packedSampleSize
		else
			if #values > 0 then
				saveRun(runsBySignature, firstFrameId, firstOffset, values)
				values = {}
			end
			previousFrameId = nil
			offset += 4
		end
	end
	saveRun(runsBySignature, firstFrameId, firstOffset, values)
end

local function parseCounterSeries(data: buffer, frames: { FrameSample }, counters: { CounterDescriptor }, chunks: { ChunkDescriptor }): { [number]: CounterSeries? }
	local seriesById: { [number]: CounterSeries? } = {}
	if #frames == 0 or #counters == 0 then
		return seriesById
	end

	local selectedFrameIds: { [number]: boolean } = {}
	for _, frame in frames do
		selectedFrameIds[frame.FrameId] = true
	end

	local runsBySignature: { [string]: { PackedRun } } = {}
	local valueBits = buffer.create(8)
	for _, chunk in chunks do
		if bit32.band(chunk.Kind, 0xFFFF) == auxiliaryChunkKind and bit32.rshift(chunk.Kind, 16) == counterHistorySubtype then
			scanHistoryChunk(data, chunk, selectedFrameIds, valueBits, runsBySignature)
		end
	end

	local valuesByCounterId: { [number]: { [number]: number } } = {}
	for _, runs in runsBySignature do
		if #runs < #counters or #runs % #counters ~= 0 then
			continue
		end
		table.sort(runs, function(left: PackedRun, right: PackedRun): boolean
			return left.Offset < right.Offset
		end)
		for runIndex, run in runs do
			local counterId = (runIndex - 1) % #counters + 1
			local valuesByFrameId = valuesByCounterId[counterId]
			if valuesByFrameId == nil then
				valuesByFrameId = {}
				valuesByCounterId[counterId] = valuesByFrameId
			end
			for index, value in run.Values do
				valuesByFrameId[run.FirstFrameId + index - 1] = value
			end
		end
	end

	for _, counter in counters do
		local samples = table.create(#frames) :: { CounterSample }
		local minimumValue = math.huge
		local maximumValue = -math.huge
		local valuesByFrameId = valuesByCounterId[counter.CounterId]
		if valuesByFrameId ~= nil then
			for _, frame in frames do
				local value = valuesByFrameId[frame.FrameId]
				if value ~= nil then
					samples[#samples + 1] = {
						FrameId = frame.FrameId,
						Value = value,
					}
					minimumValue = math.min(minimumValue, value)
					maximumValue = math.max(maximumValue, value)
				end
			end
		end

		if #samples == 0 then
			minimumValue = 0
			maximumValue = 0
		end
		seriesById[counter.CounterId] = {
			CounterId = counter.CounterId,
			Samples = samples,
			CurrentValue = if #samples > 0 then samples[#samples].Value else 0,
			MinimumValue = minimumValue,
			MaximumValue = maximumValue,
		}
	end
	return seriesById
end

function CaptureDecoder.ParseCounters(data: buffer, frames: { FrameSample }): CounterCatalog
	local chunks = readChunks(data)
	local counters, countersById = parseCounterDescriptors(data, chunks)
	return {
		Counters = counters,
		CountersById = countersById,
		SeriesById = parseCounterSeries(data, frames, counters, chunks),
	}
end

local function readEventChunkDescriptors(data: buffer): { [number]: ChunkDescriptor }
	local descriptorsById: { [number]: ChunkDescriptor } = {}
	for _, chunk in readChunks(data) do
		if bit32.band(chunk.Kind, 0xFFFF) == eventChunkKind and chunk.ChunkId ~= 0 and chunk.ByteCount % logEntrySize == 0 then
			descriptorsById[chunk.ChunkId] = chunk
		end
	end
	return descriptorsById
end

local function measureReferencedRanges(frames: { FrameSample }): { [number]: ReferencedRange }
	local rangesByChunkId: { [number]: ReferencedRange } = {}
	for _, frame in frames do
		for _, threadLog in frame.ThreadLogs do
			if threadLog.IsRemoved or threadLog.LogEntriesNum == 0 or threadLog.LogStartLocator == 0 then
				continue
			end

			local chunkId = math.floor(threadLog.LogStartLocator / uint32Scale)
			local logicalEntryIndex = threadLog.LogStartLocator - chunkId * uint32Scale
			local logicalEnd = logicalEntryIndex + threadLog.LogEntriesNum
			local range = rangesByChunkId[chunkId]
			if range == nil then
				rangesByChunkId[chunkId] = {
					LastLogicalEntryIndexExclusive = logicalEnd,
				}
			else
				range.LastLogicalEntryIndexExclusive = math.max(
					range.LastLogicalEntryIndexExclusive,
					logicalEnd
				)
			end
		end
	end
	return rangesByChunkId
end

function CaptureDecoder.BuildEventStorage(data: buffer, frames: { FrameSample }): EventStorageCatalog
	local descriptorsById = readEventChunkDescriptors(data)
	local rangesByChunkId = measureReferencedRanges(frames)
	local chunksById: { [number]: EventChunk? } = {}

	for chunkId, range in rangesByChunkId do
		local descriptor = descriptorsById[chunkId]
		if descriptor == nil then
			continue
		end

		local entryCount = descriptor.ByteCount / logEntrySize
		local lastLogicalEntryIndexExclusive = range.LastLogicalEntryIndexExclusive
		if entryCount > lastLogicalEntryIndexExclusive then
			continue
		end

		chunksById[chunkId] = {
			ChunkId = chunkId,
			PayloadOffset = descriptor.PayloadOffset,
			ByteCount = descriptor.ByteCount,
			EntryCount = entryCount,
			FirstLogicalEntryIndex = lastLogicalEntryIndexExclusive - entryCount,
			LastLogicalEntryIndexExclusive = lastLogicalEntryIndexExclusive,
		}
	end

	return {
		ChunksById = chunksById,
	}
end

local function getThreadLogReadRange(catalog: EventStorageCatalog, threadLog: ThreadLogSample): (number?, number?)
	if threadLog.IsRemoved or threadLog.LogEntriesNum == 0 or threadLog.LogStartLocator == 0 then
		return nil, nil
	end

	local chunkId = math.floor(threadLog.LogStartLocator / uint32Scale)
	local logicalEntryIndex = threadLog.LogStartLocator - chunkId * uint32Scale
	local logicalEnd = logicalEntryIndex + threadLog.LogEntriesNum
	local chunk = catalog.ChunksById[chunkId]
	if chunk == nil or logicalEntryIndex < chunk.FirstLogicalEntryIndex or logicalEnd > chunk.LastLogicalEntryIndexExclusive then
		return nil, nil
	end

	return
		chunk.PayloadOffset + (logicalEntryIndex - chunk.FirstLogicalEntryIndex) * logEntrySize,
		threadLog.LogEntriesNum * logEntrySize
end

function CaptureDecoder.CopyThreadLog(data: buffer, catalog: EventStorageCatalog, threadLog: ThreadLogSample): buffer?
	local sourceOffset, byteCount = getThreadLogReadRange(catalog, threadLog)
	if sourceOffset == nil or byteCount == nil then
		return nil
	end

	local entries = buffer.create(byteCount)
	buffer.copy(entries, 0, data, sourceOffset, byteCount)
	return entries
end

return table.freeze(CaptureDecoder)
