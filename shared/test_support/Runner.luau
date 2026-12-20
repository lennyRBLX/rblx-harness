-- Owns readiness, bounded execution, capture control, collection and cleanup.
-- Records the driver's and each subject's source digest so a later edit marks
-- the run stale.
const COLLECTION_ATTRIBUTE = "CollectionState"
const WORKLOAD_ATTRIBUTE = "WorkloadState"
const PROFILER_ATTRIBUTE = "ProfilerState"
const COLLECTED_ATTRIBUTE = "Collected"
const CANCEL_ATTRIBUTE = "Cancel"
const RUN_ID_ATTRIBUTE = "RunId"
const STATE_ATTRIBUTE = "State"
const READY_ATTRIBUTE = "Ready"
const FAILURE_LIMIT = 16
const SOURCE_LIMIT = 128
const OWNED_LIMIT = 512
const METRIC_LIMIT = 32

const RunService = game:GetService("RunService")

const MicroProfilerCapture = require(script.Parent.MicroProfilerCapture)
const Codec = require(script.Parent.Codec)

const m = {}

-- privates

local function bound(maximum: number, value: number?, default: number?): number
	const chosen = if value == nil then default else value
	assert(
		type(chosen) == "number" and chosen == chosen and chosen > 0 and chosen <= maximum,
		"invalid bound"
	)
	return chosen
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

-- Run one spec under `driver` and print its buffer records. Yields until the
-- run is collected or its collection window ends.
local function runAsync(driver: Instance, spec: any): any
	const side = if RunService:IsServer() then "SERVER" else "CLIENT"
	const prefix = side .. "|" .. driver.Name .. "|"
	const run = assert(driver:GetAttribute(RUN_ID_ATTRIBUTE), "RunId required")
	const timeout = bound(600, spec.timeout, 60)
	const readyTimeout = bound(600, spec.readyTimeout, 30)
	const collectionTimeout = bound(300, spec.collectionTimeout, 30)
	const cleanupTimeout = bound(30, spec.cleanupTimeout, 5)
	const spikeLimit = bound(256, spec.spikeLimit, 128)
	assert(spikeLimit % 1 == 0, "integer spike limit required")

	const result = {
		id = spec.id,
		status = "unrun",
		passed = 0,
		failed = 0,
		skipped = 0,
		reason = "no assertions",
		metrics = {},
		sources = {},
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
			table.insert(result.sources, {
				instance = path,
				digest = Codec.digest(source),
			})
		end
	end

	const owned = {}
	const context = {}
	local cleaned = false
	local started = false
	local executionDeadline = nil
	local state = "readiness"

	local function recordFailure(why: any, id: string?)
		if result.failed >= FAILURE_LIMIT then
			result.failed += 1
			return
		end

		const reason = Codec.reason(if type(why) == "function" then why() else why)
		result.failed += 1
		if result.failed == 1 then
			result.reason = reason
		end

		result.failures = result.failures or {}
		table.insert(result.failures, {
			id = id or "check-" .. tostring(result.failed),
			reason = reason,
		})
	end

	local function setState(value: string)
		state = value
		setAttribute(driver, STATE_ATTRIBUTE, value)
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
			result.passed += 1
		else
			recordFailure(why, id)
		end
	end

	function context:within(id: string, actual: number, expected: number, limit: number)
		const delta = math.abs(actual - expected)
		if delta <= limit then
			result.passed += 1
		else
			recordFailure(function()
				return string.format("%s Δ=%.6g limit %.6g", id, delta, limit)
			end, id)
		end
	end

	function context:metric(method: string, workload: string, kind: string, thresholdMs: number)
		assert(state ~= "measurement", "declare metrics before measurement")
		assert(
			kind == "script" or kind == "scheduling" or kind == "setup" or kind == "teardown",
			"unsupported timing kind"
		)
		const threshold = math.floor(bound(600000, thresholdMs) * 1000 + 0.5)
		assert(threshold > 0, "threshold below precision")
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
				const seconds = bound(5, spec.capture.seconds, 0.5)
				assert(seconds >= 0.05, "profiler window must be at least 0.05 seconds")
				const frames = bound(256, spec.capture.frames, 32)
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
		result.status = if cancelled then "cancelled" else "timeout"
		if result.failed == 0 then
			result.reason = result.status .. " in " .. state
		end
	elseif work.error then
		const readiness = string.find(tostring(work.error), "readiness timeout", 1, true)
		result.status = if cancelled then "cancelled" elseif readiness then "timeout" else "fail"
		recordFailure(work.error, "worker")
	else
		result.status = "unrun"
		if result.failed > 0 then
			result.status = "fail"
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
		return Codec.records(side, driver.Name, run, Codec.encode(result))
	end)
	if ok then
		for _, record in records do
			print(record)
		end
	else
		print(prefix .. "FAIL|" .. Codec.reason(records))
	end

	-- Keep the run available for evidence collection.
	const waitOk, flagged = pcall(waitFlagAsync, driver, COLLECTED_ATTRIBUTE, collectionTimeout)
	const collected = waitOk and flagged
	local final = if collected then "complete" else "timeout"
	if driver:GetAttribute(CANCEL_ATTRIBUTE) then
		final = "cancelled"
	end

	setAttribute(driver, COLLECTION_ATTRIBUTE, final)
	setState(if final == "complete" then "completion" else final)
	return result
end

-- publics

-- Drivers written before RunAsync still call `run`.
m.run = runAsync
m.RunAsync = runAsync

return m
