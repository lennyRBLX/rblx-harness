-- Owns readiness, bounded execution, capture control, collection and cleanup.
-- Records the driver's and each subject's source digest so a later edit marks
-- the run stale, and the directives each was compiled under. A run without a
-- driver script gets a folder of its own.
const COLLECTION_ATTRIBUTE = "CollectionState"
const WORKLOAD_ATTRIBUTE = "WorkloadState"
const PROFILER_ATTRIBUTE = "ProfilerState"
const COLLECTED_ATTRIBUTE = "Collected"
const PROGRESS_ATTRIBUTE = "Progress"
const FOLDER_PREFIX = "HarnessRun_"
const OPERATION_LIMIT = 1000000000
const CANCEL_ATTRIBUTE = "Cancel"
const RUN_ID_ATTRIBUTE = "RunId"
const STATE_ATTRIBUTE = "State"
const READY_ATTRIBUTE = "Ready"
const ERROR_ATTRIBUTE = "Error"
const FOLDER_SCRIPT = "Runner"
const DONE_ATTRIBUTE = "Done"
const FAILURE_LIMIT = 16
const SOURCE_LIMIT = 128
const OWNED_LIMIT = 512
const METRIC_LIMIT = 32
const SERIES_LIMIT = 64
const TOKEN_LIMIT = 96
const CASE_LIMIT = 64

const ReplicatedStorage = game:GetService("ReplicatedStorage")
const ServerStorage = game:GetService("ServerStorage")
const RunService = game:GetService("RunService")
const Workspace = game:GetService("Workspace")
const Players = game:GetService("Players")
const Player = Players.LocalPlayer

const MicroProfilerCapture = require(script.Parent.MicroProfilerCapture)
const Codec = require(script.Parent.Codec)

const m = {}

-- privates

local function bound(name: string, maximum: number, value: number?, default: number?): number
	const chosen = if value == nil then default else value
	const valid = type(chosen) == "number" and chosen > 0 and chosen <= maximum
	if not valid then
		error(`{name} must be a number above 0 and at most {maximum}, not {chosen}`, 2)
	end

	return chosen :: number
end

local function identity(name: string, id: any): string
	const valid = type(id) == "string"
		and #id <= TOKEN_LIMIT
		and string.match(id, "^[%w_%.:/%-]+$")
	if not valid then
		error(`{name} must be 1 to {TOKEN_LIMIT} letters, digits or _ . : / -, not "{id}"`, 2)
	end

	return id
end

local function micros(seconds: number): number
	return math.floor(seconds * 1000000 + 0.5)
end

local function setAttribute(driver: Instance, name: string, value: any)
	pcall(driver.SetAttribute, driver, name, value)
end

local function waitFlagAsync(driver: Instance, flag: string, seconds: number): boolean
	const deadline = os.clock() + seconds
	repeat
		if driver:GetAttribute(CANCEL_ATTRIBUTE) then
			error("cancelled", 2)
		end

		if driver:GetAttribute(flag) then
			return true
		end

		task.wait(0.05)
	until os.clock() >= deadline

	return false
end

local function setWindow(metrics: { any }, kinds: { [string]: boolean }, window: number)
	for _, metric in metrics do
		if kinds[metric.kind] then
			metric.window = window
		end
	end
end

-- The `--!optimize` level above the first statement of `source`, or nil without
-- one, and whether `--!native` is there.
local function readDirectives(source: string): (number?, boolean)
	local optimize = nil
	local native = false
	local _, last = string.find(source, "^%s*")
	local line = string.match(source, "^%-%-([^\n]*)", last + 1)
	while line do
		local stop = last + 2 + #line
		const fence = string.match(line, "^%[(=*)%[")
		const level = string.match(line, "^!optimize%s+(%d+)")
		if fence then
			_, stop = string.find(source, "]" .. fence .. "]", last + 1, true)
		elseif level then
			-- The compiler reads a higher level as 2.
			optimize = math.min(tonumber(level), 2)
		elseif string.match(line, "^!native%s*$") then
			native = true
		end

		_, last = string.find(source, "^%s*", (stop or #source) + 1)
		line = string.match(source, "^%-%-([^\n]*)", last + 1)
	end
	return optimize, native
end

-- The folder that stands in for a driver script and carries the run's
-- attributes. A playtest client cannot use ServerStorage.
local function makeFolder(run: string): Folder
	assert(#run <= 80 and string.match(run, "^[%w_%.:%-]+$"), "invalid run ID")
	const client = RunService:IsRunning() and not RunService:IsServer()
	const folder = Instance.new("Folder")
	folder.Name = FOLDER_PREFIX .. run
	folder.Archivable = false
	setAttribute(folder, RUN_ID_ATTRIBUTE, run)
	setAttribute(folder, READY_ATTRIBUTE, true)
	folder.Parent = if client then ReplicatedStorage else ServerStorage
	return folder
end

-- ` at INDEX: DETAIL`, with either part left out when it is missing.
local function sampleText(index: any, detail: any): string
	const place = if index == nil then "" else " at " .. tostring(index)
	if detail == nil then
		return place
	end

	return place .. ": " .. tostring(if type(detail) == "function" then detail() else detail)
end

-- The players' round trip in milliseconds, or nil without a player. The
-- server reports its slowest player.
local function readPing(): number?
	local slowest = nil
	for _, player in if Player then { Player } else Players:GetPlayers() do
		const ok, ping = pcall(player.GetNetworkPing, player)
		if ok then
			slowest = math.max(slowest or 0, ping * 1000)
		end
	end
	return slowest
end

-- Run one spec and print its buffer records. `given` is the driver, or a run
-- ID for a run without one, which gets a folder of its own. Yields until the
-- run is collected or its collection window ends.
local function runAsync(given: Instance | string, spec: any): any
	const side = if RunService:IsServer() then "SERVER" else "CLIENT"
	const timeout = bound("timeout", 600, spec.timeout, 60)
	const readyTimeout = bound("readyTimeout", 600, spec.readyTimeout, 30)
	const collectionTimeout = bound("collectionTimeout", 300, spec.collectionTimeout, 30)
	const cleanupTimeout = bound("cleanupTimeout", 30, spec.cleanupTimeout, 5)
	const spikeLimit = bound("spikeLimit", 256, spec.spikeLimit, 128)
	assert(spikeLimit % 1 == 0, "integer spike limit required")
	const alone = type(given) == "string"
	const driver = if alone then makeFolder(given) else given
	const name = if alone then FOLDER_SCRIPT else driver.Name
	const prefix = side .. "|" .. name .. "|"
	const run = assert(driver:GetAttribute(RUN_ID_ATTRIBUTE), "RunId required")

	const result = {
		id = spec.id,
		status = "unrun",
		passed = 0,
		failed = 0,
		skipped = 0,
		reason = "no assertions",
		metrics = {},
		sources = {},
		cases = {},
	}
	-- A copy without source reads empty, and Studio cannot compare it.
	const seen = {}
	for _, instance in { driver, table.unpack(spec.subjects or {}) } do
		const ok, source = pcall(function()
			return (instance :: any).Source
		end)
		const path = Codec.instancePath(instance)
		const recorded = seen[path] or #result.sources >= SOURCE_LIMIT
		if ok and type(source) == "string" and source ~= "" and not recorded then
			seen[path] = true
			const optimize, native = readDirectives(source)
			table.insert(result.sources, {
				instance = path,
				digest = Codec.digest(source),
				optimize = optimize,
				native = native,
			})
		end
	end

	const owned = {}
	const context = { driver = driver }
	const series = {}
	-- The open case holds its counts until its frame rate is known.
	local open = nil
	local tracking = false
	local missed = nil
	local cleaned = false
	local started = false
	local executionDeadline = nil
	local state = "readiness"

	-- Only a run without a driver publishes these; drivers keep their own.
	local function publish(attribute: string, value: any)
		if alone then
			setAttribute(driver, attribute, value)
		end
	end

	local function addFailure(target: any, id: string, reason: string)
		target.failed += 1
		if target == result and result.failed == 1 then
			result.reason = reason
			publish(ERROR_ATTRIBUTE, reason)
		end

		target.failures = target.failures or {}
		table.insert(target.failures, { id = id, reason = reason })
	end

	local function recordFailure(why: any, id: string?)
		const target = open or result
		if target.failed >= FAILURE_LIMIT then
			target.failed += 1
			return
		end

		const reason = Codec.reason(if type(why) == "function" then why() else why)
		addFailure(target, id or "check-" .. tostring(target.failed + 1), reason)
	end

	local function recordPass()
		const target = open or result
		target.passed += 1
	end

	local function setState(value: string)
		state = value
		setAttribute(driver, STATE_ATTRIBUTE, value)
		publish(PROGRESS_ATTRIBUTE, value)
	end

	-- Turn each series from `first` on into one check. Work that did not finish
	-- reports only the samples that broke their limit.
	local function settleSeries(first: number, finished: boolean)
		for index = first, #series do
			const entry = series[index]
			if entry.text then
				recordFailure(entry.text, entry.id)
			elseif finished and entry.count == 0 then
				recordFailure(entry.id .. " has no samples", entry.id)
			elseif finished then
				recordPass()
			end
		end
		for index = #series, first, -1 do
			table.remove(series, index)
		end
	end

	local function readRates(case: any)
		case.reads += 1
		case.physics += Workspace:GetRealPhysicsFPS()
		const ping = readPing()
		if ping then
			case.pings += 1
			case.pingTotal += ping
		end
	end

	-- Count frames and keep the worst one-second window: the furthest from the
	-- target, or the slowest without one.
	local function onFrame()
		const case = open
		if not case then
			return
		end

		case.frames += 1
		case.windowFrames += 1
		const now = os.clock()
		const elapsed = now - case.windowBegin
		if elapsed < 1 then
			return
		end

		const rate = case.windowFrames / elapsed
		const stray = if case.target then math.abs(rate - case.target) else -rate
		if not case.worst or stray > case.worstStray then
			case.worst, case.worstStray = rate, stray
		end

		case.windowBegin, case.windowFrames = now, 0
		readRates(case)
	end

	-- Record the open case. Its checks count only when its rate held.
	local function closeCase(finished: boolean): string
		const case = open
		settleSeries(case.firstSeries, finished)
		readRates(case)
		open = nil
		const target, tolerance = case.target, case.tolerance
		const rate = if case.frames > 0 then case.frames / (os.clock() - case.begin) else nil
		const worst = case.worst or rate
		local held = true
		if target then
			held = rate ~= nil
				and math.abs(rate - target) <= tolerance
				and math.abs(worst - target) <= tolerance
		end

		local status = "pass"
		if not held or (case.failed == 0 and not finished) then
			status = "unrun"
		elseif case.failed > 0 then
			status = "fail"
		end

		if status == "unrun" then
			result.skipped += 1
			local why = " ran no frame"
			if held then
				why = " did not finish"
			elseif rate then
				why = string.format(
					" ran at %.1f fps, worst second %.1f, target %.6g±%.6g",
					rate,
					worst,
					target,
					tolerance
				)
			end

			missed = missed or case.id .. why
		else
			result.passed += case.passed
			for _, failure in case.failures or {} do
				if result.failed < FAILURE_LIMIT then
					const id = string.sub(case.id .. "/" .. failure.id, 1, TOKEN_LIMIT)
					addFailure(result, id, Codec.reason(case.id .. ": " .. failure.reason))
				else
					result.failed += 1
				end
			end
			result.failed += case.failed - #(case.failures or {})
		end

		table.insert(result.cases, {
			id = case.id,
			status = status,
			frameRate = rate,
			worstRate = worst,
			physicsRate = case.physics / case.reads,
			ping = if case.pings > 0 then case.pingTotal / case.pings else nil,
			target = target,
			tolerance = tolerance,
			passed = case.passed,
			failed = case.failed,
		})
		return status
	end

	local function cleanupAsync()
		if cleaned then
			return
		end

		cleaned = true
		const slice = cleanupTimeout / math.max(1, #owned)
		for index = #owned, 1, -1 do
			const outcome = { done = false, ok = false, why = "cleanup timeout" }
			const thread = task.spawn(function()
				outcome.ok, outcome.why = pcall(owned[index])
				outcome.done = true
			end)
			const deadline = os.clock() + slice
			while not outcome.done and os.clock() < deadline do
				task.wait()
			end

			if not outcome.done then
				task.cancel(thread)
			end

			if not outcome.done or not outcome.ok then
				result.status = "fail"
				recordFailure(function()
					return "cleanup: " .. tostring(outcome.why)
				end, "cleanup")
			end
		end

		table.clear(owned)
	end

	function context:own(release: () -> ())
		assert(not cleaned and #owned < OWNED_LIMIT, "ownership closed or limit reached")
		table.insert(owned, release)
	end

	function context:instance(instance: Instance): Instance
		self:own(function()
			instance:Destroy()
		end)
		return instance
	end

	function context:connection(connection: RBXScriptConnection): RBXScriptConnection
		self:own(function()
			connection:Disconnect()
		end)
		return connection
	end

	function context:task(thread: thread): thread
		self:own(function()
			if coroutine.status(thread) ~= "dead" then
				task.cancel(thread)
			end
		end)
		return thread
	end

	function context:restore(object: any, key: any, value: any)
		const before = object[key]
		object[key] = value
		self:own(function()
			if object[key] == value then
				object[key] = before
			end
		end)
	end

	function context:check(condition: any, why: any, id: string?)
		if condition then
			recordPass()
		else
			recordFailure(why, id)
		end
	end

	-- `index` and `detail` say where the value was taken and print on failure.
	function context:within(
		id: string,
		actual: number,
		expected: number,
		limit: number,
		index: any,
		detail: any
	)
		const delta = math.abs(actual - expected)
		if delta <= limit then
			recordPass()
		else
			recordFailure(function()
				const text = string.format("%s Δ=%.6g limit %.6g", id, delta, limit)
				return text .. sampleText(index, detail)
			end, id)
		end
	end

	-- Declare a quantity whose every sample must stay at or below `limit`. It
	-- counts as one check when its case, or else the workload, ends.
	function context:series(id: string, limit: number): any
		assert(#series < SERIES_LIMIT, "series limit")
		const name = identity("series id", id)
		const entry = { id = name, limit = limit, count = 0, worst = nil, text = nil }
		table.insert(series, entry)
		return entry
	end

	-- Keep the worst sample and where it was taken. A `detail` function is
	-- called only for a new worst sample over the limit.
	function context:sample(entry: any, value: number, index: any, detail: any)
		entry.count += 1
		const worst = entry.worst
		if worst and (worst ~= worst or value <= worst) then
			return
		end

		entry.worst = value
		if not (value <= entry.limit) then
			const text = string.format("%s %.6g limit %.6g", entry.id, value, entry.limit)
			entry.text = text .. sampleText(index, detail)
		end
	end

	-- Show `text` as the progress of a run without a driver.
	function context:progress(text: string)
		publish(PROGRESS_ATTRIBUTE, text)
	end

	-- Run `body` as one case, record its frame rate, physics rate and ping, and
	-- return its status. With `frameRate` and `tolerance` the case is unrun and
	-- its checks do not count when its average or worst second leaves them. A
	-- playtest client counts the frames it draws: an idle one draws about 15 a
	-- second while `Heartbeat` stays near 60.
	function context:case(id: string, options: any, body: (any) -> ()): string
		assert(not open, "cases cannot nest")
		assert(#result.cases < CASE_LIMIT, "case limit")
		const rate = options.frameRate
		const target = if rate then bound("frameRate", 1000, rate) else nil
		const now = os.clock()
		if not tracking then
			tracking = true
			const client = RunService:IsRunning() and not RunService:IsServer()
			const frame = if client then RunService.PreRender else RunService.Heartbeat
			self:connection(frame:Connect(onFrame))
		end

		publish(PROGRESS_ATTRIBUTE, id)
		open = {
			id = identity("case id", id),
			target = target,
			tolerance = if target then bound("tolerance", 1000, options.tolerance) else nil,
			passed = 0,
			failed = 0,
			firstSeries = #series + 1,
			begin = now,
			frames = 0,
			windowBegin = now,
			windowFrames = 0,
			reads = 0,
			physics = 0,
			pings = 0,
			pingTotal = 0,
		}
		const ok, why = pcall(body, self)
		if not ok then
			recordFailure(why, "error")
		end

		return closeCase(ok)
	end

	-- Declare a timing. `operations` says how many operations each observation
	-- repeats, so a comparison can report the cost of one.
	function context:metric(
		method: string,
		workload: string,
		kind: string,
		thresholdMs: number,
		operations: number?
	)
		assert(state ~= "measurement", "declare metrics before measurement")
		assert(
			kind == "script" or kind == "scheduling" or kind == "setup" or kind == "teardown",
			"unsupported timing kind"
		)
		const threshold = math.floor(bound("thresholdMs", 600000, thresholdMs) * 1000 + 0.5)
		assert(threshold > 0, "threshold below precision")
		assert(
			operations == nil or bound("operations", OPERATION_LIMIT, operations) % 1 == 0,
			"operations must be a whole number"
		)
		for _, existing in result.metrics do
			assert(
				existing.method ~= method or existing.workload ~= workload or existing.kind ~= kind,
				"duplicate metric"
			)
		end

		assert(#result.metrics < METRIC_LIMIT, "metric limit")
		const metric = {
			method = method,
			workload = workload,
			kind = kind,
			threshold = threshold,
			operations = operations,
			count = 0,
			total = 0,
			maximum = 0,
			window = 0,
			spikeCount = 0,
			overflow = 0,
			spikes = {},
		}
		table.insert(result.metrics, metric)
		return metric
	end

	function context:observe(metric: any, seconds: number)
		assert(seconds == seconds and seconds >= 0 and seconds <= 600, "invalid duration")
		const duration = micros(seconds)
		metric.count += 1
		metric.total += duration
		metric.maximum = math.max(metric.maximum, duration)
		if duration <= metric.threshold then
			return
		end

		metric.spikeCount += 1
		if #metric.spikes < spikeLimit then
			table.insert(metric.spikes, { metric.count, duration })
		else
			metric.overflow += 1
		end
	end

	function context:measure(metric: any, callback: () -> ())
		const begin = os.clock()
		callback()
		self:observe(metric, os.clock() - begin)
	end

	function context:scope(method: string, workload: string, index: number): string
		return `Harness/{run}/{spec.id}/{method}/{workload}/measurement/{index}`
	end

	setState("readiness")
	setAttribute(driver, WORKLOAD_ATTRIBUTE, "unexecuted")
	setAttribute(driver, PROFILER_ATTRIBUTE, if spec.capture then "pending" else "not-required")

	const work = { done = false, error = nil }
	const worker = task.spawn(function()
		const ok, why = pcall(function()
			assert(waitFlagAsync(driver, READY_ATTRIBUTE, readyTimeout), "readiness timeout")
			started = true
			executionDeadline = os.clock() + timeout
			setState("setup")
			const setupBegin = os.clock()
			if spec.setup then
				spec.setup(context)
			end

			setWindow(result.metrics, { setup = true }, micros(os.clock() - setupBegin))
			setState("warm-up")
			if spec.warmup then
				spec.warmup(context)
			end

			for _, metric in result.metrics do
				if metric.kind == "script" or metric.kind == "scheduling" then
					metric.count, metric.total, metric.maximum = 0, 0, 0
					metric.spikeCount, metric.overflow = 0, 0
					table.clear(metric.spikes)
				end
			end

			setState("measurement")
			setAttribute(driver, WORKLOAD_ATTRIBUTE, "running")
			local capture = nil
			if spec.capture then
				const seconds = bound("capture.seconds", 5, spec.capture.seconds, 0.5)
				assert(seconds >= 0.05, "profiler window must be at least 0.05 seconds")
				const frames = bound("capture.frames", 256, spec.capture.frames, 32)
				assert(frames % 1 == 0, "profiler frame limit must be a whole number")
				capture = MicroProfilerCapture.Stage(driver, run)
				setAttribute(driver, PROFILER_ATTRIBUTE, "capturing")
				const datamodel = if side == "SERVER" then "Server" else "Client"
				task.spawn(MicroProfilerCapture.RunAsync, capture, datamodel, seconds, frames)
				while capture.status == "pending" do
					task.wait()
				end

				if capture.status ~= "recording" then
					error(capture.error or "profiler stopped before workload", 2)
				end
			end

			const begin = os.clock()
			spec.workload(context)
			settleSeries(1, true)
			setWindow(
				result.metrics,
				{ script = true, scheduling = true },
				micros(os.clock() - begin)
			)
			setAttribute(driver, WORKLOAD_ATTRIBUTE, "complete")
			if not capture then
				return
			end

			setState("capture")
			while capture.status == "recording" or capture.status == "exporting" do
				task.wait()
			end

			if capture.status ~= "complete" then
				error(capture.error or "profiler capture failed", 2)
			end

			if driver:GetAttribute(PROFILER_ATTRIBUTE) ~= "saved" then
				setAttribute(driver, PROFILER_ATTRIBUTE, "available")
			end
		end)
		work.error = if ok then nil else why
		work.done = true
	end)

	const deadline = os.clock() + readyTimeout + timeout
	while
		not work.done
		and not driver:GetAttribute(CANCEL_ATTRIBUTE)
		and os.clock() < (executionDeadline or deadline)
	do
		task.wait(0.05)
	end

	const cancelled = driver:GetAttribute(CANCEL_ATTRIBUTE)
	if not work.done then
		-- Capture owns a separate thread so cancelling the workload cannot skip
		-- profiler cleanup.
		task.cancel(worker)
		if open then
			closeCase(false)
		end

		settleSeries(1, false)
		result.status = if cancelled then "cancelled" else "timeout"
		if result.failed == 0 then
			result.reason = result.status .. " in " .. state
		end
	elseif work.error then
		const readiness = string.find(tostring(work.error), "readiness timeout", 1, true)
		result.status = if cancelled then "cancelled" elseif readiness then "timeout" else "fail"
		recordFailure(work.error, "worker")
		settleSeries(1, false)
	else
		result.status = "unrun"
		if result.failed > 0 then
			result.status = "fail"
		elseif missed then
			result.reason = missed
		elseif result.passed > 0 then
			result.status = "pass"
			result.reason = "-"
		end
	end

	if spec.capture and result.status ~= "pass" then
		const capture = MicroProfilerCapture.Get(driver)
		if not capture or capture.status == "failed" then
			setAttribute(driver, PROFILER_ATTRIBUTE, "failed")
		end
	end

	if started and driver:GetAttribute(WORKLOAD_ATTRIBUTE) ~= "complete" then
		setAttribute(driver, WORKLOAD_ATTRIBUTE, result.status)
	end

	setState("collection")
	const cleanupBegin = os.clock()
	cleanupAsync()
	setWindow(result.metrics, { teardown = true }, micros(os.clock() - cleanupBegin))
	-- Zero-count metrics were never measured, so they are not observations.
	for index = #result.metrics, 1, -1 do
		if result.metrics[index].count == 0 then
			table.remove(result.metrics, index)
		end
	end

	const ok, records = pcall(function()
		return Codec.records(side, name, run, Codec.encode(result))
	end)
	if ok then
		for _, record in records do
			print(record)
		end
		if result.status ~= "pass" then
			publish(ERROR_ATTRIBUTE, result.reason)
		end
	else
		print(prefix .. "FAIL|" .. Codec.reason(records))
		publish(ERROR_ATTRIBUTE, Codec.reason(records))
	end

	publish(DONE_ATTRIBUTE, if ok then result.status else "fail")

	-- Keep the run available for evidence collection.
	const waitOk, flagged = pcall(waitFlagAsync, driver, COLLECTED_ATTRIBUTE, collectionTimeout)
	const collected = waitOk and flagged
	local final = if collected then "complete" else "timeout"
	if driver:GetAttribute(CANCEL_ATTRIBUTE) then
		final = "cancelled"
	end

	setAttribute(driver, COLLECTION_ATTRIBUTE, final)
	setState(if final == "complete" then "completion" else final)
	if alone then
		driver:Destroy()
	end

	return result
end

-- publics

-- Drivers written before RunAsync still call `run`.
m.run = runAsync
m.RunAsync = runAsync

return m
